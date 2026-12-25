//! Validated configuration for the anchored-preset core runtime.

use serde::{Deserialize, Serialize};

use crate::error::CoreError;

/// Supported configuration schema version (CoreConfig v2).
pub const CONFIG_SCHEMA_VERSION: u32 = 2;
/// Default byte cap inspected during first-turn classification.
pub const DEFAULT_MAX_CLASSIFY_BYTES: usize = 32_768;
/// Minimum allowed byte cap so short prompts are never truncated to empty.
pub const MIN_MAX_CLASSIFY_BYTES: usize = 256;
/// Upper bound protecting synchronous classification latency.
pub const MAX_MAX_CLASSIFY_BYTES: usize = 1_048_576;

/// Core configuration passed once as JSON when constructing `AnchoredRuntime`.
///
/// All fields are required in JSON (`deny_unknown_fields`, no serde defaults)
/// so defaults live exclusively in the TypeScript Schemastery schema.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CoreConfig {
    /// Wire contract version (must equal `2`).
    pub schema_version: u32,
    /// Promote the session on `turn/end` even if Turn 1 executed zero tool calls.
    pub promote_on_turn_end: bool,
    /// Preserve active guardrail sections during Turn-1 anchoring.
    pub preserve_guardrail_sections: bool,
    /// Suppress optional runtime contexts once anchored.
    pub suppress_optional_contexts: bool,
    /// Automatically detect Full-Power ("满血模式") prompts on user messages.
    pub full_power_auto_detect: bool,
    /// Maximum UTF-8 prefix bytes inspected by the classifier.
    pub max_classify_bytes: usize,
    /// Host section orders resolved via `ctx.systemPrompt.getSectionOrder(...)`
    /// that must be preserved during Turn-1 anchoring.
    pub preserved_section_orders: Vec<f64>,
}

impl Default for CoreConfig {
    fn default() -> Self {
        Self {
            schema_version: CONFIG_SCHEMA_VERSION,
            promote_on_turn_end: true,
            preserve_guardrail_sections: true,
            suppress_optional_contexts: true,
            full_power_auto_detect: true,
            max_classify_bytes: DEFAULT_MAX_CLASSIFY_BYTES,
            preserved_section_orders: Vec::new(),
        }
    }
}

impl CoreConfig {
    /// Parse and validate configuration JSON.
    pub fn from_json(raw: &str) -> Result<Self, CoreError> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(CoreError::invalid_request(
                "CoreConfig JSON must not be empty",
            ));
        }
        let config: Self = serde_json::from_str(trimmed)
            .map_err(|err| CoreError::invalid_request(format!("invalid CoreConfig JSON: {err}")))?;
        config.validate()?;
        Ok(config)
    }

    /// Validate semantic bounds on an already deserialized configuration.
    pub fn validate(&self) -> Result<(), CoreError> {
        if self.schema_version != CONFIG_SCHEMA_VERSION {
            return Err(CoreError::invalid_request(format!(
                "unsupported schemaVersion {}, expected {CONFIG_SCHEMA_VERSION}",
                self.schema_version
            )));
        }
        if !(MIN_MAX_CLASSIFY_BYTES..=MAX_MAX_CLASSIFY_BYTES).contains(&self.max_classify_bytes) {
            return Err(CoreError::invalid_request(format!(
                "maxClassifyBytes {} must be within {MIN_MAX_CLASSIFY_BYTES}..={MAX_MAX_CLASSIFY_BYTES}",
                self.max_classify_bytes
            )));
        }
        if self
            .preserved_section_orders
            .iter()
            .any(|order| !order.is_finite())
        {
            return Err(CoreError::invalid_request(
                "preservedSectionOrders must contain only finite numbers",
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{CONFIG_SCHEMA_VERSION, CoreConfig};

    fn valid_json() -> &'static str {
        r#"{
            "schemaVersion": 2,
            "promoteOnTurnEnd": true,
            "preserveGuardrailSections": true,
            "suppressOptionalContexts": true,
            "fullPowerAutoDetect": true,
            "maxClassifyBytes": 32768,
            "preservedSectionOrders": [500, 600, 800, 9900]
        }"#
    }

    #[test]
    fn parses_complete_v2_config() {
        let cfg = CoreConfig::from_json(valid_json()).unwrap();
        assert_eq!(cfg.schema_version, CONFIG_SCHEMA_VERSION);
        assert!(cfg.promote_on_turn_end);
        assert!(cfg.preserve_guardrail_sections);
        assert!(cfg.suppress_optional_contexts);
        assert!(cfg.full_power_auto_detect);
        assert_eq!(cfg.max_classify_bytes, 32_768);
        assert_eq!(
            cfg.preserved_section_orders,
            vec![500.0, 600.0, 800.0, 9900.0]
        );
    }

    #[test]
    fn rejects_empty_missing_unknown_and_out_of_range() {
        assert!(CoreConfig::from_json("").is_err());
        assert!(CoreConfig::from_json("{}").is_err());
        assert!(
            CoreConfig::from_json(
                r#"{"schemaVersion":1,"promoteOnTurnEnd":true,"preserveGuardrailSections":true,"suppressOptionalContexts":true,"fullPowerAutoDetect":true,"maxClassifyBytes":32768,"preservedSectionOrders":[]}"#
            )
            .is_err()
        );
        assert!(
            CoreConfig::from_json(
                r#"{"schemaVersion":2,"promoteOnTurnEnd":true,"preserveGuardrailSections":true,"suppressOptionalContexts":true,"fullPowerAutoDetect":true,"maxClassifyBytes":16,"preservedSectionOrders":[]}"#
            )
            .is_err()
        );
        assert!(
            CoreConfig::from_json(
                r#"{"schemaVersion":2,"promoteOnTurnEnd":true,"preserveGuardrailSections":true,"suppressOptionalContexts":true,"fullPowerAutoDetect":true,"maxClassifyBytes":32768,"preservedSectionOrders":[],"extra":1}"#
            )
            .is_err()
        );
    }
}
