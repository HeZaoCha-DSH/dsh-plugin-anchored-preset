//! Per-session runtime state table and directive emission.
//!
//! `Runtime` owns all mutable session anchor state for one plugin Fiber.
//! It never calls back into the host: every method takes observed host facts
//! and returns a pure [`Directive`] or [`PromptPlan`] for the TypeScript shell
//! to execute, guaranteeing re-entrancy safety.

use std::collections::HashMap;

use crate::catalog::{CatalogRequest, resolve_bootstrap_catalog};
use crate::classifier::{AnchorMode, classify_task};
use crate::config::CoreConfig;
use crate::error::CoreError;
use crate::event::{MessageView, SessionEventKind};
use crate::fsm::{SessionAnchorState, fold_event};
use crate::persona::{PromptPlan, SectionView, plan_prompt};

/// Observed host facts for one agent at a decision boundary.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HostFacts {
    pub visible_tools: Vec<String>,
    pub inherited_tools: Vec<String>,
    pub plan_active: bool,
}

/// Side-effect instructions emitted by [`Runtime`] for the TypeScript shell.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Directive {
    pub release_restriction: bool,
    pub restrict_allow: Option<Vec<String>>,
    pub suppress_contexts: Option<bool>,
    pub effective_mode: Option<AnchorMode>,
    pub fallback_reason: Option<&'static str>,
}

/// Result of feeding one live session event into [`Runtime::on_event`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EventOutcome {
    pub directive: Directive,
    pub needs_facts: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct LiveSession {
    /// Immutable first-turn classified mode (never overwritten by transient `plan/mode` toggles).
    base_mode: AnchorMode,
    /// Currently active mode (`PlanMode` while plan mode is active on Turn 1, else `base_mode`).
    effective_mode: AnchorMode,
    promoted: bool,
    restricted: bool,
    suppressed: bool,
}

/// Validated, self-contained anchoring runtime for one Cordis plugin Fiber.
#[derive(Debug, Clone)]
pub struct Runtime {
    config: CoreConfig,
    sessions: HashMap<String, LiveSession>,
}

impl Runtime {
    /// Construct a [`Runtime`] from a validated `CoreConfig` JSON string.
    pub fn from_config_json(config_json: &str) -> Result<Self, CoreError> {
        let config = CoreConfig::from_json(config_json)?;
        Ok(Self::new(config))
    }

    /// Construct a [`Runtime`] from an already validated [`CoreConfig`].
    pub fn new(config: CoreConfig) -> Self {
        Self {
            config,
            sessions: HashMap::new(),
        }
    }

    /// Borrow the resolved configuration.
    pub const fn config(&self) -> &CoreConfig {
        &self.config
    }

    /// Prepare or attach a session on `agent/created`, `agent/inbox/claimed`, or HMR hydration.
    ///
    /// Idempotent: if `session_id` is already tracked, returns a no-op directive.
    pub fn prepare(
        &mut self,
        session_id: &str,
        persisted: SessionAnchorState,
        claimed: Option<&MessageView>,
        facts: &HostFacts,
    ) -> Directive {
        if self.sessions.contains_key(session_id) {
            return Directive::default();
        }

        let classified_mode = persisted.mode.or_else(|| {
            let msg = claimed?;
            if msg.source_kind.as_deref() != Some("user") {
                return None;
            }
            let trimmed = msg.text.trim();
            if trimmed.is_empty() {
                return None;
            }
            Some(classify_task(trimmed, self.config.max_classify_bytes))
        });

        let Some(base_mode) = classified_mode else {
            return Directive::default();
        };

        let decision = resolve_bootstrap_catalog(&CatalogRequest {
            mode: base_mode,
            promoted: persisted.promoted,
            visible_tools: &facts.visible_tools,
            inherited_tools: &facts.inherited_tools,
            plan_active: facts.plan_active,
        });

        let restricted = decision.restrict_allow.is_some();
        let suppressed =
            self.config.suppress_optional_contexts && (persisted.promoted || restricted);

        self.sessions.insert(
            session_id.to_owned(),
            LiveSession {
                base_mode,
                effective_mode: decision.effective_mode,
                promoted: persisted.promoted,
                restricted,
                suppressed,
            },
        );

        Directive {
            release_restriction: false,
            restrict_allow: decision.restrict_allow,
            suppress_contexts: if suppressed { Some(true) } else { None },
            effective_mode: Some(decision.effective_mode),
            fallback_reason: decision.fallback_reason,
        }
    }

    /// Handle one live `session/event` for a tracked session.
    pub fn on_event(&mut self, session_id: &str, event: &SessionEventKind) -> EventOutcome {
        let Some(session) = self.sessions.get_mut(session_id) else {
            return EventOutcome::default();
        };
        if session.promoted {
            return EventOutcome::default();
        }
        if matches!(event, SessionEventKind::PlanMode) {
            return EventOutcome {
                directive: Directive::default(),
                needs_facts: true,
            };
        }

        let current = SessionAnchorState {
            mode: Some(session.base_mode),
            promoted: session.promoted,
        };
        let Some(next) = fold_event(current, event, &self.config) else {
            return EventOutcome::default();
        };

        if next.promoted {
            session.promoted = true;
            // Once promoted to full catalog, revert transient PlanMode override back to base_mode
            // if plan mode was only active temporarily, or keep effective_mode stable:
            // keeping base_mode matches the persisted SessionAnchorState across restarts.
            session.effective_mode = session.base_mode;
            let was_restricted = session.restricted;
            session.restricted = false;
            let suppress_contexts = if self.config.suppress_optional_contexts && !session.suppressed
            {
                session.suppressed = true;
                Some(true)
            } else {
                None
            };
            return EventOutcome {
                directive: Directive {
                    release_restriction: was_restricted,
                    restrict_allow: None,
                    suppress_contexts,
                    effective_mode: Some(session.effective_mode),
                    fallback_reason: None,
                },
                needs_facts: false,
            };
        }

        EventOutcome::default()
    }

    /// Re-evaluate Turn-1 catalog restriction after `plan/mode` changed.
    pub fn reevaluate(&mut self, session_id: &str, facts: &HostFacts) -> Directive {
        let Some(session) = self.sessions.get_mut(session_id) else {
            return Directive::default();
        };
        if session.promoted {
            return Directive::default();
        }

        let was_restricted = session.restricted;
        let decision = resolve_bootstrap_catalog(&CatalogRequest {
            mode: session.base_mode,
            promoted: false,
            visible_tools: &facts.visible_tools,
            inherited_tools: &facts.inherited_tools,
            plan_active: facts.plan_active,
        });

        session.effective_mode = decision.effective_mode;
        session.restricted = decision.restrict_allow.is_some();

        let suppress_contexts = if self.config.suppress_optional_contexts {
            if session.restricted && !session.suppressed {
                session.suppressed = true;
                Some(true)
            } else if !session.restricted && session.suppressed {
                session.suppressed = false;
                Some(false)
            } else {
                None
            }
        } else {
            None
        };

        Directive {
            release_restriction: was_restricted,
            restrict_allow: decision.restrict_allow,
            suppress_contexts,
            effective_mode: Some(decision.effective_mode),
            fallback_reason: decision.fallback_reason,
        }
    }

    /// Mark restriction as failed open when `agent.ctx.get('tools').restrict()` threw.
    pub fn report_restrict_failed(&mut self, session_id: &str) -> Directive {
        let Some(session) = self.sessions.get_mut(session_id) else {
            return Directive::default();
        };
        session.restricted = false;
        if !session.promoted && session.suppressed {
            session.suppressed = false;
            return Directive {
                suppress_contexts: Some(false),
                ..Directive::default()
            };
        }
        Directive::default()
    }

    /// Remove a disposed session and return cleanup instructions.
    pub fn dispose_session(&mut self, session_id: &str) -> Directive {
        let Some(session) = self.sessions.remove(session_id) else {
            return Directive::default();
        };
        Directive {
            release_restriction: session.restricted,
            restrict_allow: None,
            suppress_contexts: if session.suppressed {
                Some(false)
            } else {
                None
            },
            effective_mode: None,
            fallback_reason: None,
        }
    }

    /// Compute the prompt transformation plan for `system-prompt/assemble`.
    pub fn assemble(
        &self,
        session_id: &str,
        model_id: Option<&str>,
        sections: &[SectionView],
    ) -> Option<PromptPlan> {
        let session = self.sessions.get(session_id)?;
        plan_prompt(
            session.effective_mode,
            session.promoted,
            session.restricted,
            model_id,
            sections,
            self.config.preserve_guardrail_sections,
            &self.config.preserved_section_orders,
        )
    }

    /// Clear all tracked sessions on plugin unload.
    pub fn clear(&mut self) {
        self.sessions.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::{HostFacts, Runtime};
    use crate::classifier::AnchorMode;
    use crate::config::CoreConfig;
    use crate::event::{MessageView, SessionEventKind};
    use crate::fsm::SessionAnchorState;

    fn sample_facts() -> HostFacts {
        HostFacts {
            visible_tools: vec![
                "pwsh".into(),
                "read".into(),
                "edit".into(),
                "write".into(),
                "web_search".into(),
                "exit_plan_mode".into(),
            ],
            inherited_tools: vec![
                "pwsh".into(),
                "read".into(),
                "edit".into(),
                "write".into(),
                "web_search".into(),
                "exit_plan_mode".into(),
            ],
            plan_active: false,
        }
    }

    #[test]
    fn prepare_is_idempotent_and_promotes_on_turn_end() {
        let mut rt = Runtime::new(CoreConfig::default());
        let facts = sample_facts();
        let d1 = rt.prepare(
            "s1",
            SessionAnchorState::default(),
            Some(&MessageView {
                source_kind: Some("user".into()),
                text: "你好！".into(),
            }),
            &facts,
        );
        assert_eq!(d1.restrict_allow, Some(vec!["pwsh".into(), "read".into()]));
        assert_eq!(d1.suppress_contexts, Some(true));

        let d2 = rt.prepare("s1", SessionAnchorState::default(), None, &facts);
        assert_eq!(d2, super::Directive::default());

        let outcome = rt.on_event("s1", &SessionEventKind::TurnEnd);
        assert!(outcome.directive.release_restriction);
        assert!(!outcome.needs_facts);

        let d3 = rt.dispose_session("s1");
        assert!(!d3.release_restriction);
        assert_eq!(d3.suppress_contexts, Some(false));
    }

    #[test]
    fn plan_mode_toggle_on_and_off_restores_original_base_mode() {
        let mut rt = Runtime::new(CoreConfig::default());
        let mut facts = sample_facts();
        let _ = rt.prepare(
            "s2",
            SessionAnchorState::default(),
            Some(&MessageView {
                source_kind: Some("user".into()),
                text: "修复报错".into(),
            }),
            &facts,
        );

        let ev = rt.on_event("s2", &SessionEventKind::PlanMode);
        assert!(ev.needs_facts);

        facts.plan_active = true;
        let on = rt.reevaluate("s2", &facts);
        assert!(on.release_restriction);
        assert_eq!(on.effective_mode, Some(AnchorMode::PlanMode));
        assert_eq!(
            on.restrict_allow,
            Some(vec!["pwsh".into(), "read".into(), "exit_plan_mode".into()])
        );

        // User runs `/plan off` before Turn 1 finishes -> restores SpecFix!
        facts.plan_active = false;
        let off = rt.reevaluate("s2", &facts);
        assert!(off.release_restriction);
        assert_eq!(off.effective_mode, Some(AnchorMode::SpecFix));
        assert_eq!(
            off.restrict_allow,
            Some(vec!["pwsh".into(), "read".into(), "edit".into()])
        );
    }

    #[test]
    fn randomized_session_lifecycle_preserves_invariants() {
        let mut rng = fastrand::Rng::with_seed(0x9001_2026);
        let pool = [
            "pwsh",
            "read",
            "edit",
            "write",
            "web_search",
            "run_code",
            "scoped_tool",
        ];
        let texts = [
            "修复报错",
            "从零开发游戏",
            "你好",
            "联网搜索 https://example.com",
        ];

        for run in 0..250 {
            let mut rt = Runtime::new(CoreConfig::default());
            let sid = format!("s-{run}");
            let visible: Vec<String> = (0..rng.usize(0..10))
                .map(|_| pool[rng.usize(0..pool.len())].to_owned())
                .collect();
            let inherited: Vec<String> = (0..rng.usize(0..10))
                .map(|_| pool[rng.usize(0..pool.len())].to_owned())
                .collect();
            let mut facts = HostFacts {
                visible_tools: visible.clone(),
                inherited_tools: inherited.clone(),
                plan_active: rng.bool(),
            };
            let d = rt.prepare(
                &sid,
                SessionAnchorState::default(),
                Some(&MessageView {
                    source_kind: Some("user".into()),
                    text: texts[rng.usize(0..texts.len())].to_owned(),
                }),
                &facts,
            );
            if let Some(ref allow) = d.restrict_allow {
                assert!(!allow.is_empty());
                for t in allow {
                    assert_ne!(t, "run_code");
                    assert!(visible.contains(t));
                    assert!(inherited.contains(t));
                }
            }

            let mut promoted = false;
            for _ in 0..10 {
                let ev = match rng.usize(0..4) {
                    0 => SessionEventKind::TurnEnd,
                    1 => SessionEventKind::ToolCall,
                    2 => SessionEventKind::PlanMode,
                    _ => SessionEventKind::Other,
                };
                let out = rt.on_event(&sid, &ev);
                if promoted {
                    assert!(out.directive.restrict_allow.is_none());
                    assert!(!out.needs_facts);
                }
                if out.directive.release_restriction
                    || matches!(ev, SessionEventKind::TurnEnd | SessionEventKind::ToolCall)
                {
                    promoted = true;
                }
                if out.needs_facts {
                    facts.plan_active = rng.bool();
                    let re = rt.reevaluate(&sid, &facts);
                    if let Some(ref allow) = re.restrict_allow {
                        assert!(!allow.is_empty());
                        for t in allow {
                            assert_ne!(t, "run_code");
                            assert!(visible.contains(t));
                            assert!(inherited.contains(t));
                        }
                    }
                }
            }

            let _ = rt.dispose_session(&sid);
        }
    }
}
