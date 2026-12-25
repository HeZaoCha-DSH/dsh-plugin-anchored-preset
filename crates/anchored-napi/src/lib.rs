//! N-API binding for `anchored-core`: typed DTOs in/out with panic protection.
//!
//! Every exported function runs inside `std::panic::catch_unwind` so panics
//! never cross the FFI boundary into the Node.js host.

mod convert;

use std::panic::AssertUnwindSafe;

use anchored_core::classifier::AnchorMode;
use anchored_core::error::CoreError;
use anchored_core::event::{FOLDABLE_EVENT_TYPES, LIVE_EVENT_TYPES};
use anchored_core::fsm::SessionAnchorState;
use anchored_core::persona::SectionView;
use anchored_core::runtime::{Directive as CoreDirective, HostFacts as CoreHostFacts, Runtime};
use napi::bindgen_prelude::*;
use napi_derive::napi;

use crate::convert::{extract_message_view, extract_session_event};

/// Binary ABI version checked by the TypeScript loader at startup.
pub const ABI_VERSION: u32 = 5;

/// Durable projection state exchanged with `ctx.sessionProjections`.
#[napi(object)]
pub struct ProjectionState {
    pub mode: Either<String, Null>,
    pub promoted: bool,
    pub full_power: Option<bool>,
}

/// Observed host facts for one agent at a decision boundary.
#[napi(object)]
pub struct HostFacts {
    pub visible_tools: Vec<String>,
    pub inherited_tools: Vec<String>,
    pub plan_active: bool,
}

/// Side-effect instructions emitted by `AnchoredRuntime` for the TS shell.
#[napi(object)]
pub struct Directive {
    pub release_restriction: bool,
    pub restrict_allow: Option<Vec<String>>,
    pub suppress_contexts: Option<bool>,
    pub effective_mode: Option<String>,
    pub fallback_reason: Option<String>,
    pub full_power: Option<bool>,
}

/// Result of feeding one live `session/event` into `AnchoredRuntime`.
#[napi(object)]
pub struct EventOutcome {
    pub directive: Directive,
    pub needs_facts: bool,
}

/// Host `AssembledSection` projection passed to `assemblePrompt`.
#[napi(object)]
pub struct SectionInput {
    pub name: String,
    pub order: Option<f64>,
    pub has_text: bool,
    pub complete: Option<bool>,
    pub replacement: Option<String>,
    pub retire: Option<bool>,
}

/// Prompt transformation plan returned to the TS shell.
#[napi(object)]
pub struct PromptPlan {
    pub persona_text: String,
    pub keep: Vec<u32>,
}

impl From<CoreDirective> for Directive {
    fn from(d: CoreDirective) -> Self {
        Self {
            release_restriction: d.release_restriction,
            restrict_allow: d.restrict_allow,
            suppress_contexts: d.suppress_contexts,
            effective_mode: d.effective_mode.map(|m| m.as_str().to_owned()),
            fallback_reason: d.fallback_reason.map(str::to_owned),
            full_power: d.full_power,
        }
    }
}

impl From<HostFacts> for CoreHostFacts {
    fn from(f: HostFacts) -> Self {
        Self {
            visible_tools: f.visible_tools,
            inherited_tools: f.inherited_tools,
            plan_active: f.plan_active,
        }
    }
}

impl From<ProjectionState> for SessionAnchorState {
    fn from(s: ProjectionState) -> Self {
        let mode_str = match s.mode {
            Either::A(ref m) => Some(m.as_str()),
            Either::B(_) => None,
        };
        Self {
            mode: mode_str.and_then(AnchorMode::parse),
            promoted: s.promoted,
            full_power: s.full_power.unwrap_or(false),
        }
    }
}

impl From<SessionAnchorState> for ProjectionState {
    fn from(s: SessionAnchorState) -> Self {
        Self {
            mode: match s.mode {
                Some(m) => Either::A(m.as_str().to_owned()),
                None => Either::B(Null),
            },
            promoted: s.promoted,
            full_power: s.full_power.then_some(true),
        }
    }
}

/// Synchronous native anchoring runtime exposed to the TypeScript Cordis shell.
#[napi]
pub struct AnchoredRuntime {
    rt: Runtime,
}

#[napi]
impl AnchoredRuntime {
    /// Construct the native runtime from a validated `CoreConfig` v2 JSON string.
    #[napi(constructor)]
    pub fn new(config_json: String) -> Result<Self> {
        let rt = guarded_sync(|| Runtime::from_config_json(&config_json))?;
        Ok(Self { rt })
    }

    /// Native ABI version for load-time handshake.
    #[napi]
    pub fn abi_version(&self) -> u32 {
        ABI_VERSION
    }

    /// Core crate version for runtime diagnostics.
    #[napi]
    pub fn core_version(&self) -> String {
        anchored_core::VERSION.to_owned()
    }

    /// Event types that can mutate the durable session projection.
    #[napi]
    pub fn foldable_event_types(&self) -> Vec<String> {
        FOLDABLE_EVENT_TYPES
            .iter()
            .map(|s| (*s).to_owned())
            .collect()
    }

    /// Event types observed by the live session runtime.
    #[napi]
    pub fn live_event_types(&self) -> Vec<String> {
        LIVE_EVENT_TYPES.iter().map(|s| (*s).to_owned()).collect()
    }

    /// Initial durable projection state (`{ mode: null, promoted: false }`).
    #[napi]
    pub fn projection_init(&self) -> ProjectionState {
        SessionAnchorState::default().into()
    }

    /// Fold one `SessionEvent` into `ProjectionState`; returns `null` when unchanged.
    #[napi]
    pub fn projection_apply(
        &self,
        state: ProjectionState,
        event: Object<'_>,
    ) -> Result<Option<ProjectionState>> {
        let max_bytes = self.rt.config().max_classify_bytes;
        let rt = &self.rt;
        guarded_sync(|| {
            let parsed_event = extract_session_event(&event, max_bytes);
            let current: SessionAnchorState = state.into();
            Ok(anchored_core::fsm::fold_event(current, &parsed_event, rt.config()).map(Into::into))
        })
    }

    /// Prepare or attach a session on `agent/created` or `agent/inbox/claimed`.
    #[napi]
    pub fn prepare(
        &mut self,
        session_id: String,
        persisted: ProjectionState,
        claimed: Option<Object<'_>>,
        facts: HostFacts,
    ) -> Result<Directive> {
        let max_bytes = self.rt.config().max_classify_bytes;
        let msg = claimed
            .as_ref()
            .map(|obj| extract_message_view(obj, max_bytes));
        let core_facts: CoreHostFacts = facts.into();
        let rt = &mut self.rt;
        guarded_sync(|| {
            Ok(rt
                .prepare(&session_id, persisted.into(), msg.as_ref(), &core_facts)
                .into())
        })
    }

    /// Feed one live `session/event` into the runtime.
    #[napi]
    pub fn on_session_event(
        &mut self,
        session_id: String,
        event: Object<'_>,
    ) -> Result<EventOutcome> {
        let max_bytes = self.rt.config().max_classify_bytes;
        let parsed_event = extract_session_event(&event, max_bytes);
        let rt = &mut self.rt;
        guarded_sync(|| {
            let out = rt.on_event(&session_id, &parsed_event);
            Ok(EventOutcome {
                directive: out.directive.into(),
                needs_facts: out.needs_facts,
            })
        })
    }

    /// Re-evaluate Turn-1 restriction after `plan/mode` changed.
    #[napi]
    pub fn reevaluate(&mut self, session_id: String, facts: HostFacts) -> Result<Directive> {
        let core_facts: CoreHostFacts = facts.into();
        let rt = &mut self.rt;
        guarded_sync(|| Ok(rt.reevaluate(&session_id, &core_facts).into()))
    }

    /// Record that `agent.ctx.tools.restrict()` threw so the session fails open.
    #[napi]
    pub fn report_restrict_failed(&mut self, session_id: String) -> Result<Directive> {
        let rt = &mut self.rt;
        guarded_sync(|| Ok(rt.report_restrict_failed(&session_id).into()))
    }

    /// Remove a disposed session and return cleanup instructions.
    #[napi]
    pub fn dispose_session(&mut self, session_id: String) -> Result<Directive> {
        let rt = &mut self.rt;
        guarded_sync(|| Ok(rt.dispose_session(&session_id).into()))
    }

    /// Plan system prompt section selection for `system-prompt/assemble`.
    #[napi]
    pub fn assemble_prompt(
        &self,
        session_id: String,
        model_id: Option<String>,
        plan_active: bool,
        sections: Vec<SectionInput>,
    ) -> Result<Option<PromptPlan>> {
        let rt = &self.rt;
        guarded_sync(|| {
            let views: Vec<SectionView> = sections
                .into_iter()
                .map(|s| SectionView {
                    name: s.name,
                    order: s.order,
                    has_text: s.has_text,
                    complete: s.complete,
                    replacement: s.replacement,
                    retire: s.retire,
                })
                .collect();
            Ok(rt
                .assemble(&session_id, model_id.as_deref(), plan_active, &views)
                .map(|plan| PromptPlan {
                    persona_text: plan.persona_text.to_owned(),
                    keep: plan.keep,
                }))
        })
    }

    /// Return whether `sessionId` currently runs in Full-Power mode.
    #[napi]
    pub fn is_full_power(&self, session_id: String) -> bool {
        self.rt.is_full_power(&session_id)
    }

    /// Explicitly toggle Full-Power mode for `sessionId` and emit a reconciliation directive.
    #[napi]
    pub fn set_full_power(&mut self, session_id: String, enabled: bool) -> Result<Directive> {
        let rt = &mut self.rt;
        guarded_sync(|| Ok(rt.set_full_power(&session_id, enabled).into()))
    }

    /// Clear all tracked sessions on plugin unload.
    #[napi]
    pub fn dispose(&mut self) -> Result<()> {
        let rt = &mut self.rt;
        guarded_sync(|| {
            rt.clear();
            Ok(())
        })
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
