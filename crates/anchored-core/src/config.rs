//! Validated configuration for the anchored-preset core engine.

use serde::{Deserialize, Serialize};

use crate::error::CoreError;

/// Supported configuration schema version.
pub const CONFIG_SCHEMA_VERSION: u32 = 1;
/// Default byte cap inspected during first-turn classification.
pub const DEFAULT_MAX_CLASSIFY_BYTES: usize = 32_768;
/// Minimum allowed byte cap so short prompts are never truncated to empty.
pub const MIN_MAX_CLASSIFY_BYTES: usize = 256;
/// Upper bound protecting synchronous classification latency.
pub const MAX_MAX_CLASSIFY_BYTES: usize = 1_048_576;

fn default_schema_version() -> u32 {
    CONFIG_SCHEMA_VERSION
}

fn default_true() -> bool {
    true
}

fn default_max_classify_bytes() -> usize {
    DEFAULT_MAX_CLASSIFY_BYTES
}

/// Core configuration passed once as JSON when constructing the native handle.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CoreConfig {
    /// Wire contract version (must equal `1`).
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    /// Promote the session on `turn/end` even if Turn 1 executed zero tool calls,
    /// preventing Turn-2+ deadlocks after conversational openings.
    #[serde(default = "default_true")]
    pub promote_on_turn_end: bool,
    /// Preserve active guardrail sections (`plan:policy`, `plan:status`, `team:policy`,
    /// `complete`, and `retire` notices) during Turn-1 anchoring.
    #[serde(default = "default_true")]
    pub preserve_guardrail_sections: bool,
    /// Maximum UTF-8 prefix bytes inspected by the classifier.
    #[serde(default = "default_max_classify_bytes")]
    pub max_classify_bytes: usize,
}

impl Default for CoreConfig {
    fn default() -> Self {
        Self {
            schema_version: CONFIG_SCHEMA_VERSION,
            promote_on_turn_end: true,
            preserve_guardrail_sections: true,
            max_classify_bytes: DEFAULT_MAX_CLASSIFY_BYTES,
        }
    }
}

impl CoreConfig {
    /// Parse and validate configuration JSON. Empty string uses defaults.
    pub fn from_json(raw: &str) -> Result<Self, CoreError> {
        let trimmed = raw.trim();
        let config: Self = if trimmed.is_empty() {
            Self::default()
        } else {
            serde_json::from_str(trimmed).map_err(|err| {
                CoreError::invalid_request(format!("invalid CoreConfig JSON: {err}"))
            })?
        };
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
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{CONFIG_SCHEMA_VERSION, CoreConfig};

    #[test]
    fn empty_or_default_object_uses_safe_defaults() {
        let from_empty = CoreConfig::from_json("").unwrap();
        let from_obj = CoreConfig::from_json("{}").unwrap();
        assert_eq!(from_empty, CoreConfig::default());
        assert_eq!(from_obj.schema_version, CONFIG_SCHEMA_VERSION);
        assert!(from_obj.promote_on_turn_end);
        assert!(from_obj.preserve_guardrail_sections);
    }

    #[test]
    fn rejects_unknown_fields_and_invalid_bounds() {
        assert!(CoreConfig::from_json(r#"{"unknownField":true}"#).is_err());
        assert!(CoreConfig::from_json(r#"{"schemaVersion":2}"#).is_err());
        assert!(CoreConfig::from_json(r#"{"maxClassifyBytes":16}"#).is_err());
    }
}
