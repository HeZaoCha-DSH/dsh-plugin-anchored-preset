# Changelog

## 0.5.0 (2026-12-25)

### Added
- **Full-Power Mode ("满血模式")**: Added `detect_full_power_intent` (with negation & disable guards), `Config.fullPowerAutoDetect`, dedicated `PERSONA_FULL_POWER` (inspired by `dsh-minimal-turbo` wish mode with Turn-1 grounding), automatic lifting of Turn-1 tool restrictions, full runtime context retention, `isFullPower`/`setFullPower` N-API methods (ABI v5), and live cross-plugin sync via `Symbol.for('dsh.harness.fullPowerSessions')`.

### Improved
- **Turn-1 Grounding, Native Tool Discipline & Subagent Prompt Contract**: Hardened `PERSONA_REACT`, `PERSONA_SPEC`, and `ANCHORED_WORKFLOW_POLICY` to emit early native reads/searches (`read`/`glob`/`grep`/`stride_*`) instead of long ungrounded reasoning stalls or shell `cat`/`rg` calls, enforce explicit `provider`+`model` whenever `reasoning_effort` is passed to `subagent`, and standardize bounded `[Objective] / [Scoped Files/Context] / [Allowed Tools & Constraints] / [Expected Output]` subagent delegation.
- **Rust `1.100.1` & CI Hygiene**: Upgraded workspace MSRV and CI pipelines to Rust `1.100.1` and migrated GitHub mirror push credentials to `GIT_CONFIG_GLOBAL` (`chmod 600`) HTTP `extraHeader`.

## 0.2.0

### Breaking Changes
- Raised `engines.dsh` target to `>=0.2.3-alpha.4 <0.3` and aligned all host integrations with real `@deepseek-ai/*` typings.
- Replaced `AnchoredCore` (JSON-string N-API) with stateful `AnchoredRuntime` (ABI v2 typed DTOs) owning the per-session table, directive calculation, and index-based prompt planning in Rust.
- Replaced manual `resolveConfig` with an exported `@deepseek-ai/schemastery` `Config` schema (`CoreConfig` v2).

### Fixes & Improvements
- Fixed `projectionApply` to return `null` when unchanged so the TS shell returns the exact same state reference (`Object.is`).
- Fixed `tools.restrict({ allow })` to intersect `visibleTools` with `inheritedTools` and omit agent-scoped tools (such as `exit_plan_mode`).
- Fixed `agent.ctx` service access to use `agent.ctx.get('tools')` / `agent.ctx.get('systemPrompt')` so un-injected scope fibers created by `createScope` never throw Cordis inject-guard errors.
- Fixed mid-Turn-1 `plan/mode` re-evaluation to lift the previous allowlist before reading `ctx.tools.getAll(agent)` and preserve immutable `base_mode` across `/plan off` toggles.
- Replaced destructive `contexts: []` clearing with `suppressRuntimeContext()`, and added mid-turn HMR session hydration during `system-prompt/assemble`.
- Removed dead `team/mode` and undocumented `agentTeams` branches, and stopped inferring Plan Mode from `exit_plan_mode` presence alone.
- Added ABI handshake (`abi-mismatch`), `package:check`, Vitest coverage gates, and multi-OS CI workflow.
