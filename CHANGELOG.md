# Changelog

## 0.2.0

### Breaking Changes
- Raised `engines.dsh` target to `>=0.2.3-alpha.4 <0.3` and aligned all host integrations with real `@deepseek-ai/*` typings.
- Replaced `AnchoredCore` (JSON-string N-API) with stateful `AnchoredRuntime` (ABI v2 typed DTOs) owning the per-session table, directive calculation, and index-based prompt planning in Rust.
- Replaced manual `resolveConfig` with an exported `@deepseek-ai/schemastery` `Config` schema (`CoreConfig` v2).

### Fixes & Improvements
- Fixed `projectionApply` to return `null` when unchanged so the TS shell returns the exact same state reference (`Object.is`).
- Fixed `tools.restrict({ allow })` to intersect `visibleTools` with `inheritedTools` and omit agent-scoped tools (such as `exit_plan_mode`).
- Replaced destructive `contexts: []` clearing with `agent.ctx.systemPrompt.suppressRuntimeContext()`.
- Removed dead `team/mode` and undocumented `agentTeams` branches, and stopped inferring Plan Mode from `exit_plan_mode` presence alone.
- Added ABI handshake (`abi-mismatch`), `package:check`, Vitest coverage gates, and multi-OS CI workflow.
