//! Approval state machine and conversation-scope grants (`contract.md` §9).
//!
//! The service is the only authority for a proposal's decision. It owns the
//! 120 second expiry, re-runs the policy and command hash on every decision,
//! serialises native confirmation, and stores the 15 minute scope grants.
//!
//! Execution is deliberately **not** here: the AI run loop owns the SSH
//! execution path and re-checks the audit key immediately before running. This
//! service only answers "may this exact proposal run once, or under an existing
//! conversation scope?".

pub mod native;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::sync::oneshot;
use uuid::Uuid;

use crate::error::{CommandError, ErrorCode};
use crate::policy;
use crate::storage;
use crate::types::approval::{
    AgentToolName, ApprovalDecision, ApprovalDecisionKind, ApprovalMode, ApprovalResult,
    ApprovalResultStatus, CapabilityTag, CommandProposal, ConfirmationSource, EffectiveScope,
    NativeConfirmation, ProposalApproval, ProposalStatus, RiskAssessment, RiskLevel,
};

use self::native::{NativeChoice, NativeConfirmer, NativeError, NativeRequest};

/// Proposal lifetime (`contract.md` §4.1, §9.1).
pub const APPROVAL_TTL: Duration = Duration::from_secs(120);
/// Conversation scope lifetime (`contract.md` §9.3).
pub const SCOPE_TTL: Duration = Duration::from_secs(15 * 60);
/// At most this many active grants per conversation (`contract.md` §9.3).
pub const MAX_SCOPES_PER_CONVERSATION: usize = 10;

const MAX_COMMAND_BYTES: usize = 8 * 1024;
const MAX_PURPOSE_BYTES: usize = 512;

/// Inputs for a new proposal. The policy assessment is computed here, not by
/// the caller, so a model cannot supply its own risk level.
pub struct ProposalDraft {
    pub run_id: String,
    pub conversation_id: String,
    pub session_id: String,
    pub host_id: String,
    pub tool: AgentToolName,
    pub command: String,
    pub purpose: String,
    /// Tool-specific argument used for the target family of non-exec tools.
    pub argument: String,
}

/// Connection details for the native dialog. Built by the command layer from
/// the stored host row; the webview cannot supply this text.
#[derive(Debug, Clone)]
pub struct HostContext {
    pub label: String,
    pub host: String,
    pub port: u16,
    pub username: String,
}

/// How the run loop should wait for this proposal.
pub enum Gate {
    /// A human decision is required. The receiver resolves on approve, deny,
    /// expiry or cancellation.
    Pending(oneshot::Receiver<ApprovalResult>),
    /// An existing conversation scope already covers this proposal. No
    /// `approvalResolved` event is sent; `proposalCreated` carries the approval.
    AutoApproved(ApprovalResult),
}

pub struct ApprovalService {
    inner: Mutex<Inner>,
    confirmer: Arc<dyn NativeConfirmer>,
}

struct Inner {
    proposals: HashMap<String, Entry>,
    scopes: Vec<ScopeGrant>,
}

struct Entry {
    proposal: CommandProposal,
    command_hash: String,
    target_family: String,
    /// Tool-specific argument used to re-derive the target family. Not part of
    /// the IPC proposal, so the webview cannot influence it.
    argument: String,
    expires_at: Instant,
    /// The decision the user originally requested. A native dialog may
    /// downgrade scope to once, so the stored result can differ.
    requested: Option<ApprovalDecisionKind>,
    result: Option<ApprovalResult>,
    waiter: Option<oneshot::Sender<ApprovalResult>>,
    deciding: bool,
    /// True once one caller has claimed the approval audit row. Prevents a
    /// duplicate `approval_decide` call from appending a second row.
    audited: bool,
}

#[derive(Debug, Clone)]
struct ScopeGrant {
    session_id: String,
    conversation_id: String,
    tool: AgentToolName,
    capabilities: Vec<CapabilityTag>,
    target_family: String,
    max_risk: RiskLevel,
    expires_at: Instant,
    created_at: Instant,
}

impl ApprovalService {
    pub fn new(confirmer: Arc<dyn NativeConfirmer>) -> Self {
        Self {
            inner: Mutex::new(Inner {
                proposals: HashMap::new(),
                scopes: Vec::new(),
            }),
            confirmer,
        }
    }

    fn lock(&self) -> Result<std::sync::MutexGuard<'_, Inner>, CommandError> {
        self.inner
            .lock()
            .map_err(|_| CommandError::internal("审批状态当前不可用。"))
    }

    /// Creates a proposal and either returns a waiter or an auto-approval from
    /// an existing conversation scope.
    pub fn create(&self, draft: ProposalDraft) -> Result<(CommandProposal, Gate), CommandError> {
        let command = draft.command.trim();
        if command.is_empty() || command.len() > MAX_COMMAND_BYTES {
            return Err(
                CommandError::invalid_argument("命令不能为空，且长度不能超过 8 KiB。")
                    .with_field("command"),
            );
        }
        // The purpose is model supplied and is shown in the native dialog and
        // IPC. Redact it here; the command itself must stay exact because it is
        // what the user approves and what the hash covers.
        let purpose = crate::audit::redact::redact_command(draft.purpose.trim());
        if purpose.is_empty() || purpose.len() > MAX_PURPOSE_BYTES {
            return Err(
                CommandError::invalid_argument("目的不能为空，且长度不能超过 512 字节。")
                    .with_field("purpose"),
            );
        }

        let evaluation = policy::evaluate(draft.tool, command, &draft.argument);
        let now = Instant::now();
        let at = storage::now_rfc3339_millis();
        let expires_at = storage::rfc3339_after(APPROVAL_TTL);
        let proposal_id = Uuid::new_v4().to_string();

        let mut inner = self.lock()?;
        inner.prune_scopes(now);
        let scope_hit = inner.scope_hit(
            &draft.session_id,
            &draft.conversation_id,
            draft.tool,
            &evaluation.risk,
            &evaluation.target_family,
            now,
        );

        let result = scope_hit.then(|| ApprovalResult {
            proposal_id: proposal_id.clone(),
            status: ApprovalResultStatus::Approved,
            decision: Some(ApprovalDecisionKind::AllowConversationScope),
            effective_scope: EffectiveScope::Conversation,
            confirmed_by: Some(ConfirmationSource::ConversationScope),
            native_confirmation: NativeConfirmation::NotRequired,
            decided_at: at.clone(),
        });
        let approval = result.as_ref().map(|result| ProposalApproval {
            mode: ApprovalMode::ConversationScope,
            confirmed_by: ConfirmationSource::ConversationScope,
            decided_at: result.decided_at.clone(),
        });

        let proposal = CommandProposal {
            proposal_id: proposal_id.clone(),
            run_id: draft.run_id,
            conversation_id: draft.conversation_id,
            session_id: draft.session_id,
            host_id: draft.host_id,
            tool: draft.tool,
            command: command.to_string(),
            purpose,
            risk: evaluation.risk.clone(),
            status: if scope_hit {
                ProposalStatus::Approved
            } else {
                ProposalStatus::Pending
            },
            created_at: at,
            expires_at,
            approval,
            execution: None,
        };

        let (sender, receiver) = oneshot::channel();
        inner.proposals.insert(
            proposal_id,
            Entry {
                proposal: proposal.clone(),
                command_hash: evaluation.command_hash,
                target_family: evaluation.target_family,
                argument: draft.argument,
                expires_at: now + APPROVAL_TTL,
                requested: result
                    .as_ref()
                    .map(|_| ApprovalDecisionKind::AllowConversationScope),
                result: result.clone(),
                waiter: if scope_hit { None } else { Some(sender) },
                deciding: false,
                audited: false,
            },
        );

        let gate = match result {
            Some(result) => Gate::AutoApproved(result),
            None => Gate::Pending(receiver),
        };
        Ok((proposal, gate))
    }

    /// Returns a proposal snapshot for the command layer (session and host
    /// checks happen before `decide`).
    pub fn proposal(&self, proposal_id: &str) -> Option<CommandProposal> {
        self.inner.lock().ok().and_then(|inner| {
            inner
                .proposals
                .get(proposal_id)
                .map(|entry| entry.proposal.clone())
        })
    }

    /// Runs the decision state machine. The native dialog is shown outside the
    /// state lock, but a per-proposal `deciding` flag prevents concurrent
    /// dialogs for the same proposal.
    pub async fn decide(
        &self,
        proposal_id: &str,
        decision: ApprovalDecision,
        host: &HostContext,
    ) -> Result<ApprovalResult, CommandError> {
        let kind = decision_kind(decision);
        let snapshot = {
            let mut inner = self.lock()?;
            let entry = inner
                .proposals
                .get_mut(proposal_id)
                .ok_or_else(approval_not_found)?;

            if let Some(result) = entry.result.clone() {
                if entry.requested == Some(kind) {
                    return Ok(result);
                }
                return Err(approval_already_decided());
            }
            if Instant::now() >= entry.expires_at {
                let result = expired_result(proposal_id);
                entry.result = Some(result.clone());
                entry.proposal.status = ProposalStatus::Expired;
                if let Some(waiter) = entry.waiter.take() {
                    let _ = waiter.send(result);
                }
                return Err(approval_expired());
            }
            if entry.deciding {
                return Err(conflict());
            }
            if !entry.proposal.risk.allowed_decisions.contains(&kind) {
                return Err(decision_not_allowed());
            }
            if kind == ApprovalDecisionKind::AllowConversationScope
                && entry.proposal.risk.level > RiskLevel::Medium
            {
                return Err(scope_not_allowed());
            }

            // Re-evaluate from the stored command, not from anything the
            // webview supplied. A changed hash means the proposal no longer
            // describes the command the user saw.
            let evaluation = policy::evaluate(
                entry.proposal.tool,
                &entry.proposal.command,
                &entry.argument,
            );
            if evaluation.command_hash != entry.command_hash {
                entry.proposal.status = ProposalStatus::Blocked;
                return Err(command_changed());
            }

            if kind == ApprovalDecisionKind::Deny {
                let result = denied_result(proposal_id, NativeConfirmation::NotRequired, false);
                entry.result = Some(result.clone());
                entry.requested = Some(kind);
                entry.proposal.status = ProposalStatus::Denied;
                // The waiter is released by `commit` only after the command
                // layer has written the approval row (best effort for a denial).
                return Ok(result);
            }

            entry.deciding = true;
            entry.proposal.status = ProposalStatus::PendingConfirmation;
            entry.proposal.clone()
        };

        let request = NativeRequest {
            host_label: host.label.clone(),
            host: host.host.clone(),
            port: host.port,
            username: host.username.clone(),
            tool: snapshot.tool,
            command: snapshot.command.clone(),
            purpose: snapshot.purpose.clone(),
            risk: snapshot.risk.clone(),
            allow_scope: kind == ApprovalDecisionKind::AllowConversationScope,
        };

        let confirmer = Arc::clone(&self.confirmer);
        let choice = tokio::task::spawn_blocking(move || confirmer.confirm(&request))
            .await
            .map_err(|_| CommandError::internal("系统确认框线程失败，已停止执行。"))?;

        let mut inner = self.lock()?;
        let (result, grant) = {
            let entry = inner
                .proposals
                .get_mut(proposal_id)
                .ok_or_else(approval_not_found)?;
            entry.deciding = false;

            // The run may have been cancelled while the dialog was open. The
            // stored cancellation/expiry result wins over the dialog.
            if let Some(existing) = entry.result.clone() {
                return Ok(existing);
            }

            match choice {
                Err(NativeError::Busy) => {
                    entry.proposal.status = ProposalStatus::Pending;
                    return Err(conflict());
                }
                Err(NativeError::Unavailable) => {
                    entry.proposal.status = ProposalStatus::Pending;
                    return Err(native_unavailable());
                }
                Ok(NativeChoice::Deny) => {
                    let result = denied_result(proposal_id, NativeConfirmation::Denied, true);
                    entry.result = Some(result.clone());
                    entry.requested = Some(kind);
                    entry.proposal.status = ProposalStatus::Denied;
                    if let Some(waiter) = entry.waiter.take() {
                        let _ = waiter.send(result.clone());
                    }
                    (result, None)
                }
                Ok(choice) => {
                    let granted =
                        native::granted_decision(choice).unwrap_or(ApprovalDecisionKind::AllowOnce);
                    let scope = granted == ApprovalDecisionKind::AllowConversationScope;
                    let result = ApprovalResult {
                        proposal_id: proposal_id.to_string(),
                        status: ApprovalResultStatus::Approved,
                        decision: Some(granted),
                        effective_scope: if scope {
                            EffectiveScope::Conversation
                        } else {
                            EffectiveScope::Once
                        },
                        confirmed_by: Some(ConfirmationSource::NativeDialog),
                        native_confirmation: NativeConfirmation::Confirmed,
                        decided_at: storage::now_rfc3339_millis(),
                    };
                    entry.result = Some(result.clone());
                    entry.requested = Some(kind);
                    entry.proposal.status = ProposalStatus::Approved;
                    entry.proposal.approval = Some(ProposalApproval {
                        mode: if scope {
                            ApprovalMode::ConversationScope
                        } else {
                            ApprovalMode::Once
                        },
                        confirmed_by: ConfirmationSource::NativeDialog,
                        decided_at: result.decided_at.clone(),
                    });
                    // The waiter is released by `commit` only after the command
                    // layer has written the approval audit row. If that write
                    // fails, `block_after_audit_failure` wakes the run with a
                    // denial instead, so an unaudited approval cannot execute.
                    let grant = scope.then(|| ScopeGrant {
                        session_id: entry.proposal.session_id.clone(),
                        conversation_id: entry.proposal.conversation_id.clone(),
                        tool: entry.proposal.tool,
                        capabilities: entry.proposal.risk.capabilities.clone(),
                        target_family: entry.target_family.clone(),
                        max_risk: entry.proposal.risk.level,
                        expires_at: Instant::now() + SCOPE_TTL,
                        created_at: Instant::now(),
                    });
                    (result, grant)
                }
            }
        };

        if let Some(grant) = grant {
            inner.insert_scope(grant);
        }
        Ok(result)
    }

    /// Releases the run loop after the command layer has persisted the
    /// approval audit row. Safe to call twice; the waiter is taken once.
    pub fn commit(&self, proposal_id: &str) {
        let Ok(mut inner) = self.inner.lock() else {
            return;
        };
        let Some(entry) = inner.proposals.get_mut(proposal_id) else {
            return;
        };
        let Some(result) = entry.result.clone() else {
            return;
        };
        if let Some(waiter) = entry.waiter.take() {
            let _ = waiter.send(result);
        }
    }

    /// Claims the single approval audit row for this proposal.
    ///
    /// Returns `true` exactly once, even if the webview repeats the same
    /// decision or the run loop races with it. The caller writes the row and
    /// must not execute if the write fails.
    pub fn claim_audit(&self, proposal_id: &str) -> bool {
        let Ok(mut inner) = self.inner.lock() else {
            return false;
        };
        let Some(entry) = inner.proposals.get_mut(proposal_id) else {
            return false;
        };
        if entry.audited {
            return false;
        }
        entry.audited = true;
        true
    }

    /// Re-checks an approved proposal immediately before execution.
    ///
    /// This is deliberately stricter than trusting the decision result: the
    /// command hash is re-derived from the stored text, the status must still be
    /// approved, and the 120 second window must not have elapsed.
    pub fn recheck_execution(&self, proposal_id: &str) -> Result<ApprovalResult, CommandError> {
        let inner = self.lock()?;
        let entry = inner
            .proposals
            .get(proposal_id)
            .ok_or_else(approval_not_found)?;
        let result = entry.result.clone().ok_or_else(|| {
            CommandError::new(ErrorCode::ApprovalRequired, "提议尚未获批，已阻止执行。")
        })?;
        if result.status != ApprovalResultStatus::Approved {
            return Err(CommandError::new(
                ErrorCode::PolicyDenied,
                "提议未获批准，已阻止执行。",
            ));
        }
        if entry.proposal.status != ProposalStatus::Approved {
            return Err(CommandError::new(
                ErrorCode::PolicyDenied,
                "提议状态已变化，已阻止执行。",
            ));
        }
        if Instant::now() >= entry.expires_at {
            return Err(approval_expired());
        }
        let evaluation = policy::evaluate(
            entry.proposal.tool,
            &entry.proposal.command,
            &entry.argument,
        );
        if evaluation.command_hash != entry.command_hash {
            return Err(command_changed());
        }
        Ok(result)
    }

    /// Fail-closed path when the approval audit row could not be written.
    /// Replaces an approval with a denial and wakes the run loop, so the model
    /// is told the command did not run and the execution path never starts.
    pub fn block_after_audit_failure(&self, proposal_id: &str) {
        let Ok(mut inner) = self.inner.lock() else {
            return;
        };
        let Some(entry) = inner.proposals.get_mut(proposal_id) else {
            return;
        };
        let result = ApprovalResult {
            proposal_id: proposal_id.to_string(),
            status: ApprovalResultStatus::Denied,
            decision: Some(ApprovalDecisionKind::Deny),
            effective_scope: EffectiveScope::NoScope,
            confirmed_by: None,
            native_confirmation: NativeConfirmation::NotRequired,
            decided_at: storage::now_rfc3339_millis(),
        };
        entry.result = Some(result.clone());
        entry.proposal.status = ProposalStatus::Blocked;
        entry.proposal.approval = None;
        if let Some(waiter) = entry.waiter.take() {
            let _ = waiter.send(result);
        }
    }

    /// Resolves a proposal as expired. Called by the run loop when its 120
    /// second wait ends. Returns `None` when the proposal is still live.
    pub fn expire(&self, proposal_id: &str) -> Option<ApprovalResult> {
        let mut inner = self.inner.lock().ok()?;
        let entry = inner.proposals.get_mut(proposal_id)?;
        if entry.result.is_some() {
            return entry.result.clone();
        }
        if Instant::now() < entry.expires_at {
            return None;
        }
        let result = expired_result(proposal_id);
        entry.result = Some(result.clone());
        entry.proposal.status = ProposalStatus::Expired;
        if let Some(waiter) = entry.waiter.take() {
            let _ = waiter.send(result.clone());
        }
        Some(result)
    }

    /// Denies every pending proposal belonging to a run (cancel path).
    ///
    /// Returns the results it created so the run loop can emit one
    /// `approvalResolved` per proposal. Proposals already resolved are left
    /// untouched.
    pub fn cancel_run(&self, run_id: &str) -> Vec<ApprovalResult> {
        let Ok(mut inner) = self.inner.lock() else {
            return Vec::new();
        };
        let mut cancelled = Vec::new();
        for entry in inner.proposals.values_mut() {
            if entry.proposal.run_id != run_id || entry.result.is_some() {
                continue;
            }
            let result = cancelled_result(&entry.proposal.proposal_id);
            entry.result = Some(result.clone());
            entry.proposal.status = ProposalStatus::Cancelled;
            if let Some(waiter) = entry.waiter.take() {
                let _ = waiter.send(result.clone());
            }
            cancelled.push(result);
        }
        cancelled
    }

    /// Drops every proposal and grant for a session. Called on close, reconnect
    /// and host deletion (`contract.md` §9.3).
    pub fn clear_session(&self, session_id: &str) {
        let Ok(mut inner) = self.inner.lock() else {
            return;
        };
        inner.scopes.retain(|scope| scope.session_id != session_id);
        let ids: Vec<String> = inner
            .proposals
            .iter()
            .filter(|(_, entry)| entry.proposal.session_id == session_id)
            .map(|(id, _)| id.clone())
            .collect();
        for id in ids {
            if let Some(entry) = inner.proposals.get_mut(&id) {
                if entry.result.is_none() {
                    let result = cancelled_result(&id);
                    entry.result = Some(result.clone());
                    entry.proposal.status = ProposalStatus::Cancelled;
                    if let Some(waiter) = entry.waiter.take() {
                        let _ = waiter.send(result);
                    }
                }
            }
            inner.proposals.remove(&id);
        }
    }

    /// Marks an approved proposal as blocked after a fail-closed re-check
    /// (audit key unavailable, session gone, policy changed). The run loop
    /// calls this instead of executing.
    pub fn mark_blocked(&self, proposal_id: &str) {
        if let Ok(mut inner) = self.inner.lock() {
            if let Some(entry) = inner.proposals.get_mut(proposal_id) {
                entry.proposal.status = ProposalStatus::Blocked;
            }
        }
    }

    #[cfg(test)]
    fn force_expired(&self, proposal_id: &str) {
        if let Ok(mut inner) = self.inner.lock() {
            if let Some(entry) = inner.proposals.get_mut(proposal_id) {
                entry.expires_at = Instant::now() - Duration::from_secs(1);
            }
        }
    }

    #[cfg(test)]
    fn scope_count(&self, conversation_id: &str) -> usize {
        self.inner
            .lock()
            .map(|inner| {
                inner
                    .scopes
                    .iter()
                    .filter(|scope| scope.conversation_id == conversation_id)
                    .count()
            })
            .unwrap_or(0)
    }
}

impl Inner {
    fn prune_scopes(&mut self, now: Instant) {
        self.scopes.retain(|scope| scope.expires_at > now);
    }

    fn scope_hit(
        &self,
        session_id: &str,
        conversation_id: &str,
        tool: AgentToolName,
        risk: &RiskAssessment,
        target_family: &str,
        now: Instant,
    ) -> bool {
        if risk.level > RiskLevel::Medium {
            return false;
        }
        self.scopes.iter().any(|scope| {
            scope.session_id == session_id
                && scope.conversation_id == conversation_id
                && scope.tool == tool
                && scope.capabilities == risk.capabilities
                && scope.target_family == target_family
                && risk.level <= scope.max_risk
                && scope.expires_at > now
        })
    }

    fn insert_scope(&mut self, grant: ScopeGrant) {
        if grant.max_risk > RiskLevel::Medium {
            return;
        }
        let now = Instant::now();
        self.prune_scopes(now);
        if let Some(existing) = self.scopes.iter_mut().find(|scope| {
            scope.session_id == grant.session_id
                && scope.conversation_id == grant.conversation_id
                && scope.tool == grant.tool
                && scope.capabilities == grant.capabilities
                && scope.target_family == grant.target_family
        }) {
            existing.expires_at = grant.expires_at;
            existing.max_risk = existing.max_risk.max(grant.max_risk);
            return;
        }
        let conversation_id = grant.conversation_id.clone();
        self.scopes.push(grant);
        let count = self
            .scopes
            .iter()
            .filter(|scope| scope.conversation_id == conversation_id)
            .count();
        if count > MAX_SCOPES_PER_CONVERSATION {
            if let Some(index) = self
                .scopes
                .iter()
                .enumerate()
                .filter(|(_, scope)| scope.conversation_id == conversation_id)
                .min_by_key(|(_, scope)| scope.created_at)
                .map(|(index, _)| index)
            {
                self.scopes.remove(index);
            }
        }
    }
}

fn decision_kind(decision: ApprovalDecision) -> ApprovalDecisionKind {
    match decision {
        ApprovalDecision::AllowOnce => ApprovalDecisionKind::AllowOnce,
        ApprovalDecision::AllowConversationScope => ApprovalDecisionKind::AllowConversationScope,
        ApprovalDecision::Deny => ApprovalDecisionKind::Deny,
    }
}

fn approval_not_found() -> CommandError {
    CommandError::new(
        ErrorCode::ApprovalNotFound,
        "该提议不存在或已失效，请刷新对话。",
    )
}

fn approval_expired() -> CommandError {
    CommandError::new(
        ErrorCode::ApprovalExpired,
        "提议已超过 120 秒有效期，请让 AI 重新提议。",
    )
}

fn approval_already_decided() -> CommandError {
    CommandError::new(
        ErrorCode::ApprovalAlreadyDecided,
        "该提议已经用另一个决策处理过。",
    )
}

fn decision_not_allowed() -> CommandError {
    CommandError::new(
        ErrorCode::DecisionNotAllowed,
        "后端不允许对该提议使用这个决策。",
    )
}

fn scope_not_allowed() -> CommandError {
    CommandError::new(
        ErrorCode::ScopeNotAllowed,
        "高危或严重命令不能创建本对话同类授权。",
    )
}

fn command_changed() -> CommandError {
    CommandError::new(
        ErrorCode::CommandChanged,
        "命令内容与提议时不一致，已阻止执行。",
    )
}

fn conflict() -> CommandError {
    CommandError::new(
        ErrorCode::Conflict,
        "已有审批确认框正在处理，请先完成或关闭它。",
    )
}

fn native_unavailable() -> CommandError {
    CommandError::new(ErrorCode::Unavailable, "无法打开系统确认框，已停止执行。")
}

fn expired_result(proposal_id: &str) -> ApprovalResult {
    ApprovalResult {
        proposal_id: proposal_id.to_string(),
        status: ApprovalResultStatus::Expired,
        decision: None,
        effective_scope: EffectiveScope::NoScope,
        confirmed_by: None,
        native_confirmation: NativeConfirmation::NotRequired,
        decided_at: storage::now_rfc3339_millis(),
    }
}

fn denied_result(
    proposal_id: &str,
    native_confirmation: NativeConfirmation,
    by_native_dialog: bool,
) -> ApprovalResult {
    ApprovalResult {
        proposal_id: proposal_id.to_string(),
        status: ApprovalResultStatus::Denied,
        decision: Some(ApprovalDecisionKind::Deny),
        effective_scope: EffectiveScope::NoScope,
        confirmed_by: by_native_dialog.then_some(ConfirmationSource::NativeDialog),
        native_confirmation,
        decided_at: storage::now_rfc3339_millis(),
    }
}

fn cancelled_result(proposal_id: &str) -> ApprovalResult {
    ApprovalResult {
        proposal_id: proposal_id.to_string(),
        status: ApprovalResultStatus::Denied,
        decision: Some(ApprovalDecisionKind::Deny),
        effective_scope: EffectiveScope::NoScope,
        confirmed_by: None,
        native_confirmation: NativeConfirmation::NotRequired,
        decided_at: storage::now_rfc3339_millis(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    struct FakeConfirmer {
        choices: Mutex<VecDeque<Result<NativeChoice, NativeError>>>,
        seen: Mutex<Vec<NativeRequest>>,
    }

    impl FakeConfirmer {
        fn new(choices: Vec<Result<NativeChoice, NativeError>>) -> Arc<Self> {
            Arc::new(Self {
                choices: Mutex::new(choices.into()),
                seen: Mutex::new(Vec::new()),
            })
        }
    }

    impl NativeConfirmer for FakeConfirmer {
        fn confirm(&self, request: &NativeRequest) -> Result<NativeChoice, NativeError> {
            self.seen.lock().expect("seen").push(request.clone());
            self.choices
                .lock()
                .expect("choices")
                .pop_front()
                .unwrap_or(Ok(NativeChoice::Deny))
        }
    }

    fn draft(command: &str) -> ProposalDraft {
        ProposalDraft {
            run_id: "run-1".to_string(),
            conversation_id: "conversation-1".to_string(),
            session_id: "session-1".to_string(),
            host_id: "host-1".to_string(),
            tool: AgentToolName::ExecCommand,
            command: command.to_string(),
            purpose: "测试提议".to_string(),
            argument: String::new(),
        }
    }

    fn host() -> HostContext {
        HostContext {
            label: "演示主机".to_string(),
            host: "demo.example".to_string(),
            port: 22,
            username: "demo".to_string(),
        }
    }

    async fn approve(
        service: &ApprovalService,
        command: &str,
        decision: ApprovalDecision,
    ) -> ApprovalResult {
        let (proposal, gate) = service.create(draft(command)).expect("proposal");
        assert!(matches!(gate, Gate::Pending(_)));
        service
            .decide(&proposal.proposal_id, decision, &host())
            .await
            .expect("decision")
    }

    #[tokio::test]
    async fn allow_once_requires_the_native_dialog_and_records_it() {
        let confirmer = FakeConfirmer::new(vec![Ok(NativeChoice::AllowOnce)]);
        let service = ApprovalService::new(confirmer.clone());
        let result = approve(&service, "cat /etc/hosts", ApprovalDecision::AllowOnce).await;
        assert_eq!(result.status, ApprovalResultStatus::Approved);
        assert_eq!(result.decision, Some(ApprovalDecisionKind::AllowOnce));
        assert_eq!(result.effective_scope, EffectiveScope::Once);
        assert_eq!(result.confirmed_by, Some(ConfirmationSource::NativeDialog));
        assert_eq!(result.native_confirmation, NativeConfirmation::Confirmed);
        assert_eq!(confirmer.seen.lock().expect("seen").len(), 1);
    }

    #[tokio::test]
    async fn deny_does_not_open_the_native_dialog() {
        let confirmer = FakeConfirmer::new(vec![]);
        let service = ApprovalService::new(confirmer.clone());
        let result = approve(&service, "cat /etc/hosts", ApprovalDecision::Deny).await;
        assert_eq!(result.status, ApprovalResultStatus::Denied);
        assert_eq!(result.native_confirmation, NativeConfirmation::NotRequired);
        assert!(confirmer.seen.lock().expect("seen").is_empty());
    }

    #[tokio::test]
    async fn a_cancelled_dialog_is_a_denial_not_an_error() {
        let confirmer = FakeConfirmer::new(vec![Ok(NativeChoice::Deny)]);
        let service = ApprovalService::new(confirmer);
        let result = approve(&service, "cat /etc/hosts", ApprovalDecision::AllowOnce).await;
        assert_eq!(result.status, ApprovalResultStatus::Denied);
        assert_eq!(result.native_confirmation, NativeConfirmation::Denied);
        assert_eq!(result.confirmed_by, Some(ConfirmationSource::NativeDialog));
    }

    #[tokio::test]
    async fn a_high_risk_proposal_cannot_request_scope() {
        let confirmer = FakeConfirmer::new(vec![]);
        let service = ApprovalService::new(confirmer);
        let (proposal, _) = service
            .create(draft("sudo cat /etc/shadow"))
            .expect("proposal");
        let error = service
            .decide(
                &proposal.proposal_id,
                ApprovalDecision::AllowConversationScope,
                &host(),
            )
            .await
            .expect_err("scope must be rejected");
        assert_eq!(error.code, ErrorCode::DecisionNotAllowed);
    }

    #[tokio::test]
    async fn duplicate_same_decision_is_idempotent_and_a_different_one_is_rejected() {
        let confirmer = FakeConfirmer::new(vec![Ok(NativeChoice::AllowOnce)]);
        let service = ApprovalService::new(confirmer);
        let (proposal, _) = service.create(draft("cat /etc/hosts")).expect("proposal");
        let first = service
            .decide(&proposal.proposal_id, ApprovalDecision::AllowOnce, &host())
            .await
            .expect("first");
        let second = service
            .decide(&proposal.proposal_id, ApprovalDecision::AllowOnce, &host())
            .await
            .expect("idempotent");
        assert_eq!(first, second);

        let error = service
            .decide(&proposal.proposal_id, ApprovalDecision::Deny, &host())
            .await
            .expect_err("different decision");
        assert_eq!(error.code, ErrorCode::ApprovalAlreadyDecided);
    }

    #[tokio::test]
    async fn an_expired_proposal_fails_closed_and_wakes_the_run() {
        let confirmer = FakeConfirmer::new(vec![]);
        let service = ApprovalService::new(confirmer);
        let (proposal, gate) = service.create(draft("cat /etc/hosts")).expect("proposal");
        let Gate::Pending(receiver) = gate else {
            panic!("expected a pending gate");
        };
        service.force_expired(&proposal.proposal_id);
        let error = service
            .decide(&proposal.proposal_id, ApprovalDecision::AllowOnce, &host())
            .await
            .expect_err("expired");
        assert_eq!(error.code, ErrorCode::ApprovalExpired);
        let result = receiver.await.expect("expiry result");
        assert_eq!(result.status, ApprovalResultStatus::Expired);
    }

    #[tokio::test]
    async fn a_scope_grant_covers_the_same_family_but_not_high_risk() {
        let confirmer = FakeConfirmer::new(vec![Ok(NativeChoice::AllowConversationScope)]);
        let service = ApprovalService::new(confirmer);
        let first = approve(
            &service,
            "systemctl restart nginx",
            ApprovalDecision::AllowConversationScope,
        )
        .await;
        assert_eq!(first.effective_scope, EffectiveScope::Conversation);
        assert_eq!(first.confirmed_by, Some(ConfirmationSource::NativeDialog));

        let (second, gate) = service
            .create(draft("systemctl restart nginx"))
            .expect("second proposal");
        assert_eq!(second.status, ProposalStatus::Approved);
        assert_eq!(
            second
                .approval
                .as_ref()
                .map(|approval| approval.confirmed_by),
            Some(ConfirmationSource::ConversationScope)
        );
        let Gate::AutoApproved(result) = gate else {
            panic!("scope hit must auto-approve");
        };
        assert_eq!(result.effective_scope, EffectiveScope::Conversation);

        let (high, gate) = service
            .create(draft("sudo systemctl stop nginx"))
            .expect("high proposal");
        assert!(matches!(gate, Gate::Pending(_)));
        assert_eq!(high.status, ProposalStatus::Pending);
    }

    #[tokio::test]
    async fn a_downgraded_dialog_does_not_create_a_scope() {
        let confirmer = FakeConfirmer::new(vec![Ok(NativeChoice::AllowOnce)]);
        let service = ApprovalService::new(confirmer);
        let result = approve(
            &service,
            "systemctl restart nginx",
            ApprovalDecision::AllowConversationScope,
        )
        .await;
        assert_eq!(result.decision, Some(ApprovalDecisionKind::AllowOnce));
        assert_eq!(result.effective_scope, EffectiveScope::Once);

        let (_, gate) = service
            .create(draft("systemctl restart nginx"))
            .expect("second proposal");
        assert!(matches!(gate, Gate::Pending(_)));
    }

    #[tokio::test]
    async fn cancel_run_wakes_pending_proposals_as_denied() {
        let confirmer = FakeConfirmer::new(vec![]);
        let service = ApprovalService::new(confirmer);
        let (proposal, gate) = service.create(draft("cat /etc/hosts")).expect("proposal");
        let Gate::Pending(receiver) = gate else {
            panic!("expected a pending gate");
        };
        service.cancel_run("run-1");
        let result = receiver.await.expect("cancel result");
        assert_eq!(result.status, ApprovalResultStatus::Denied);
        assert_eq!(
            service.proposal(&proposal.proposal_id).unwrap().status,
            ProposalStatus::Cancelled
        );
    }

    #[tokio::test]
    async fn clearing_a_session_removes_scopes_and_proposals() {
        let confirmer = FakeConfirmer::new(vec![Ok(NativeChoice::AllowConversationScope)]);
        let service = ApprovalService::new(confirmer);
        approve(
            &service,
            "systemctl restart nginx",
            ApprovalDecision::AllowConversationScope,
        )
        .await;
        assert_eq!(service.scope_count("conversation-1"), 1);
        service.clear_session("session-1");
        assert_eq!(service.scope_count("conversation-1"), 0);
        let (_, gate) = service
            .create(draft("systemctl restart nginx"))
            .expect("after clear");
        assert!(matches!(gate, Gate::Pending(_)));
    }

    #[tokio::test]
    async fn native_dialog_failures_leave_the_proposal_pending() {
        let confirmer = FakeConfirmer::new(vec![
            Err(NativeError::Unavailable),
            Ok(NativeChoice::AllowOnce),
        ]);
        let service = ApprovalService::new(confirmer);
        let (proposal, _) = service.create(draft("cat /etc/hosts")).expect("proposal");
        let error = service
            .decide(&proposal.proposal_id, ApprovalDecision::AllowOnce, &host())
            .await
            .expect_err("dialog unavailable");
        assert_eq!(error.code, ErrorCode::Unavailable);
        assert_eq!(
            service.proposal(&proposal.proposal_id).unwrap().status,
            ProposalStatus::Pending
        );
        let result = service
            .decide(&proposal.proposal_id, ApprovalDecision::AllowOnce, &host())
            .await
            .expect("retry");
        assert_eq!(result.status, ApprovalResultStatus::Approved);
    }

    #[tokio::test]
    async fn scope_grants_are_capped_per_conversation() {
        let mut choices = Vec::new();
        for _ in 0..=MAX_SCOPES_PER_CONVERSATION {
            choices.push(Ok(NativeChoice::AllowConversationScope));
        }
        let confirmer = FakeConfirmer::new(choices);
        let service = ApprovalService::new(confirmer);
        for index in 0..=MAX_SCOPES_PER_CONVERSATION {
            let command = format!("cat /opt/demo-{index}/app.log");
            approve(&service, &command, ApprovalDecision::AllowConversationScope).await;
        }
        assert_eq!(
            service.scope_count("conversation-1"),
            MAX_SCOPES_PER_CONVERSATION
        );
    }
}
