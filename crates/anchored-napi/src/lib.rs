//! N-API binding for `anchored-core`: JSON strings in, JSON strings out.
//!
//! Every exported function runs inside `std::panic::catch_unwind` so panics
//! never cross the FFI boundary into the Node.js host.

use std::panic::AssertUnwindSafe;

use anchored_core::engine::Engine;
use anchored_core::error::CoreError;
use napi::bindgen_prelude::*;
use napi_derive::napi;

/// Synchronous native anchoring handle exposed to the TypeScript Cordis adapter.
#[napi]
pub struct AnchoredCore {
    engine: Engine,
}

#[napi]
impl AnchoredCore {
    /// Construct the native handle from a validated `CoreConfig` JSON string.
    #[napi(constructor)]
    pub fn new(config_json: String) -> Result<Self> {
        let engine = guarded_sync(|| Engine::new(&config_json))?;
        Ok(Self { engine })
    }

    /// Classify a first-turn user message and return a JSON `ClassificationReport`.
    #[napi]
    pub fn classify(&self, text: String) -> Result<String> {
        let engine = &self.engine;
        guarded_sync(|| engine.classify_json(&text))
    }

    /// Fold one durable session event into `SessionAnchorState` (JSON in, JSON out).
    #[napi]
    pub fn fold_event(&self, state_json: String, event_json: String) -> Result<String> {
        let engine = &self.engine;
        guarded_sync(|| engine.fold_event_json(&state_json, &event_json))
    }

    /// Compute Turn-1 bootstrap tool restriction (JSON in, JSON out).
    #[napi]
    pub fn resolve_catalog(&self, request_json: String) -> Result<String> {
        let engine = &self.engine;
        guarded_sync(|| engine.resolve_catalog_json(&request_json))
    }

    /// Transform assembled system prompt sections (JSON in, JSON out).
    #[napi]
    pub fn assemble_prompt(&self, request_json: String) -> Result<String> {
        let engine = &self.engine;
        guarded_sync(|| engine.assemble_prompt_json(&request_json))
    }

    /// Core crate version for runtime diagnostics.
    #[napi]
    pub fn core_version(&self) -> String {
        anchored_core::VERSION.to_owned()
    }
}

fn guarded_sync<T, F>(operation: F) -> Result<T>
where
    F: FnOnce() -> std::result::Result<T, CoreError>,
{
    match std::panic::catch_unwind(AssertUnwindSafe(operation)) {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(error)) => Err(napi::Error::from_reason(error.js_message())),
        Err(_panic) => Err(napi::Error::from_reason(
            CoreError::internal("anchored-core panicked").js_message(),
        )),
    }
}
