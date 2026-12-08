//! Deterministic task-anchoring core for DeepSeek Harness (`@harnessagent/anchored-preset`).
//!
//! This crate owns pure, synchronous, host-independent decision logic:
//! - multi-signal first-turn user intent classification ([`classifier`]);
//! - monotonic, deadlock-free session anchor state transitions ([`fsm`]);
//! - capability-aware first-turn bootstrap tool catalog selection ([`catalog`]);
//! - guardrail-preserving system prompt section transformation ([`persona`]);
//! - validated JSON-in / JSON-out facade for the N-API addon ([`engine`]).

#![forbid(unsafe_code)]

pub mod catalog;
pub mod classifier;
pub mod config;
pub mod engine;
pub mod error;
pub mod fsm;
pub mod persona;

/// Crate version surfaced to TypeScript diagnostics.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
