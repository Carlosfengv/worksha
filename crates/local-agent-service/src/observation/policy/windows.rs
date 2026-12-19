//! Per-request sizing, after authorization and before ranking or consuming attempts.
//! The body stays here. Dispatch snapshots only contain the winning token counts.
use super::{Reason, trace::Journal};
use crate::observation::{
    context_budget::{self, Counter},
    dynamic_turn,
};
use axum::response::Response;
use local_agent_core::{
    model_services::{ContextBudget, policy::RoutingPolicy},
    providers::ConfigError,
    routing::Selection,
};
use serde_json::Value;
use std::collections::HashMap;

pub(super) struct Windows {
    input: Value,
    initial: bool,
    backup: bool,
    counts: HashMap<Counter, ContextBudget>,
    overflow: Option<ContextBudget>,
}

impl Windows {
    pub fn new(input: Value, agent: &str, selected: &Selection) -> Self {
        let mut counts = HashMap::new();
        if let Some(budget) = selected.service.as_ref().and_then(|s| s.budget.clone()) {
            counts.insert(
                Counter::for_provider(Some(&selected.version.provider)),
                budget,
            );
        }
        Self {
            initial: matches!(agent, "claude" | "claude-desktop")
                && dynamic_turn::claude_initial_prompt(&input),
            input,
            backup: selected.reason == "budget_downgraded",
            counts,
            overflow: None,
        }
    }

    pub fn rejection(&self, budget: &ContextBudget) -> Response {
        if self.backup {
            crate::observation::budget::error(&ConfigError::new(
                "budget_fallback_exhausted",
                "备用服务上下文不足",
            ))
        } else if self.initial {
            context_budget::initial_prompt_conflict(budget, None)
        } else {
            context_budget::rejection(budget)
        }
    }

    pub fn overflow_response(&self) -> Option<Response> {
        self.overflow.as_ref().map(|budget| self.rejection(budget))
    }

    // Shares only input counts for identical tokenizers. Each leaf has its own
    // ceiling. A group has a placeholder provider until its child plan opens.
    pub async fn fits(&mut self, candidate: &mut Selection) -> Result<bool, ConfigError> {
        let Some(service) = candidate.service.as_mut() else {
            return Err(ConfigError::new(
                "invalid_record",
                "候选缺少已发布的模型能力",
            ));
        };
        if service.pending_child.is_some() {
            return Ok(true);
        }
        let provider = &candidate.version.provider;
        let counter = Counter::for_provider(Some(provider));
        let mut budget = if let Some(budget) = self.counts.get(&counter) {
            budget.clone()
        } else {
            let result = context_budget::evaluate(
                self.input.clone(),
                service.capabilities.clone(),
                provider.clone(),
                None,
            )
            .await
            .map_err(|message| ConfigError::new("context_unavailable", message))?;
            self.counts.insert(counter, result.budget.clone());
            result.budget
        };
        budget.context_window = service.capabilities.context_window;
        if context_budget::over_limit(&budget) {
            let excess = |b: &ContextBudget| {
                b.input_tokens
                    .saturating_add(b.output_tokens)
                    .saturating_sub(b.context_window.into())
            };
            if self
                .overflow
                .as_ref()
                .is_none_or(|b| excess(&budget) < excess(b))
            {
                self.overflow = Some(budget);
            }
            return Ok(false);
        }
        service.budget = Some(budget);
        Ok(true)
    }

    pub async fn filter(
        &mut self,
        candidates: &mut Vec<Selection>,
        policy: &RoutingPolicy,
        journal: &mut Journal,
    ) -> Result<bool, ConfigError> {
        let mut first_skipped = false;
        for mut candidate in std::mem::take(candidates) {
            if self.fits(&mut candidate).await? {
                candidates.push(candidate);
            } else {
                first_skipped |= candidates.is_empty();
                journal.candidate(&candidate, policy, Reason::ContextWindowExceeded);
            }
        }
        Ok(first_skipped)
    }
}

// Reserve two generations and the largest observed result batch (including
// parallel calls). This is a preference, never a reason to reject a valid send.
// Use the portable estimate for forecasting only; fits() counts each real body.
fn result_allowance(input: &Value) -> u64 {
    let mut peak = 0u64;
    let mut batch = 0u64;
    for message in input["messages"].as_array().into_iter().flatten() {
        if message["role"] == "assistant" {
            batch = 0;
        }
        for result in message["content"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|part| part["type"] == "tool_result")
        {
            let bytes = result.to_string();
            let ascii = bytes.chars().filter(char::is_ascii).count() as u64;
            let estimate = ascii.div_ceil(3) + (bytes.chars().count() as u64 - ascii) * 2;
            batch = batch.saturating_add(estimate + estimate.div_ceil(10) + 16);
            peak = peak.max(batch);
        }
    }
    // A small answer limit does not bound the data returned by a tool.
    peak.max(4096)
}

pub(super) fn prefer_tool_room(candidates: &mut [Selection], windows: &Windows) -> bool {
    if candidates.len() < 2 || windows.input["tool_choice"]["type"] == "none" {
        return false;
    }
    let allowance = result_allowance(&windows.input);
    let room = |candidate: &Selection| {
        candidate
            .service
            .as_ref()
            .and_then(|s| s.budget.as_ref())
            .is_some_and(|b| {
                b.input_tokens
                    .saturating_add(b.output_tokens.saturating_mul(2))
                    .saturating_add(allowance.max(b.output_tokens))
                    <= u64::from(b.context_window)
            })
    };
    if candidates.first().is_none_or(room)
        || candidates.iter().any(|c| {
            c.service.as_ref().is_none_or(|s| {
                s.mode != "default"
                    || s.routing_rule.is_some()
                    || s.pending_child.is_some()
                    || s.has_strict_account()
            })
        })
        || !candidates.iter().any(room)
    {
        return false;
    }
    candidates.sort_by_key(|c| !room(c));
    true
}
