//! JSON-in / JSON-out engine facade consumed by the N-API binding.

use crate::catalog::{CatalogDecision, CatalogRequest, resolve_bootstrap_catalog};
use crate::classifier::{ClassificationReport, classify_detailed};
use crate::config::CoreConfig;
use crate::error::CoreError;
use crate::fsm::{SessionAnchorState, SessionEventInput, fold_event};
use crate::persona::{PromptAssembleRequest, PromptSectionItem, assemble_prompt_sections};

/// Validated, thread-safe (`Send + Sync`) anchoring engine.
#[derive(Debug, Clone)]
pub struct Engine {
    config: CoreConfig,
}

impl Engine {
    /// Construct an [`Engine`] from a JSON configuration string.
    pub fn new(config_json: &str) -> Result<Self, CoreError> {
        let config = CoreConfig::from_json(config_json)?;
        Ok(Self { config })
    }

    /// Borrow the resolved configuration.
    pub const fn config(&self) -> &CoreConfig {
        &self.config
    }

    /// Classify a first-turn user message and return a JSON [`ClassificationReport`].
    pub fn classify_json(&self, text: &str) -> Result<String, CoreError> {
        let report: ClassificationReport = classify_detailed(text, self.config.max_classify_bytes);
        serde_json::to_string(&report).map_err(|err| {
            CoreError::internal(format!("failed to encode ClassificationReport: {err}"))
        })
    }

    /// Fold one durable session event into [`SessionAnchorState`] (JSON in, JSON out).
    pub fn fold_event_json(&self, state_json: &str, event_json: &str) -> Result<String, CoreError> {
        let state: SessionAnchorState = serde_json::from_str(state_json).map_err(|err| {
            CoreError::invalid_request(format!("invalid SessionAnchorState JSON: {err}"))
        })?;
        let event: SessionEventInput = serde_json::from_str(event_json).map_err(|err| {
            CoreError::invalid_request(format!("invalid SessionEventInput JSON: {err}"))
        })?;
        let next = fold_event(state, &event, &self.config);
        serde_json::to_string(&next).map_err(|err| {
            CoreError::internal(format!("failed to encode SessionAnchorState: {err}"))
        })
    }

    /// Compute Turn-1 bootstrap tool restriction (JSON in, JSON out).
    pub fn resolve_catalog_json(&self, request_json: &str) -> Result<String, CoreError> {
        let request: CatalogRequest = serde_json::from_str(request_json).map_err(|err| {
            CoreError::invalid_request(format!("invalid CatalogRequest JSON: {err}"))
        })?;
        let decision: CatalogDecision = resolve_bootstrap_catalog(&request);
        serde_json::to_string(&decision)
            .map_err(|err| CoreError::internal(format!("failed to encode CatalogDecision: {err}")))
    }

    /// Transform system prompt sections (JSON in, JSON out).
    pub fn assemble_prompt_json(&self, request_json: &str) -> Result<String, CoreError> {
        let request: PromptAssembleRequest = serde_json::from_str(request_json).map_err(|err| {
            CoreError::invalid_request(format!("invalid PromptAssembleRequest JSON: {err}"))
        })?;
        let sections: Vec<PromptSectionItem> =
            assemble_prompt_sections(&request, self.config.preserve_guardrail_sections);
        serde_json::to_string(&sections).map_err(|err| {
            CoreError::internal(format!("failed to encode PromptSectionItem[]: {err}"))
        })
    }
}
