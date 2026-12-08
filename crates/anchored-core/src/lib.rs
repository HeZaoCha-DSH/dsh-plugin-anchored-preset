//! Deterministic task-anchoring core for DeepSeek Harness (`@harnessagent/anchored-preset`).
//!
//! This crate owns pure, synchronous, host-independent decision logic:
//! - normalized host event and message models ([`event`]);
//! - multi-signal first-turn user intent classification ([`classifier`]);
//! - monotonic, deadlock-free session anchor state transitions ([`fsm`]);
//! - capability-aware first-turn bootstrap tool catalog selection ([`catalog`]);
//! - guardrail-preserving system prompt section planning ([`persona`]);
//! - per-session runtime state and directive emission ([`runtime`]).

#![forbid(unsafe_code)]

pub mod catalog;
pub mod classifier;
pub mod config;
pub mod error;
pub mod event;
pub mod fsm;
pub mod persona;
pub mod runtime;

/// Crate version surfaced to TypeScript diagnostics.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
