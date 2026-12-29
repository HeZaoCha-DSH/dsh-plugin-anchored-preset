# Changelog

## 0.5.4 (2026-12-29)

### Fixed
- **DSH `0.4.x` Built-in Preset Skills & `progress-updates` Parity**: Configured `skill-filesystem.customSkillDirs` in `cordis.patch.yml` to discover `@deepseek-ai/dsh-agent-preset/skills` (`dsh-doc`, `dsh-upgrade-plugin`) across profile, host Loader, and Electron `app.asar` resolution roots (falling back to `[]` on DSH `0.3.x`), and mounted `@deepseek-ai/dsh-progress-updates` with a safe module-availability `disabled: !!js` guard so `0.4.x` activates cleanly while `0.3.x` reports zero `never started` fibers.
- **Coding-Score Tie Classification (`classifier.rs`)**: Non-zero coding ties (`spec_score == react_score > 0`, e.g. prompts combining `edit` and `新增`) now classify as `SpecFix` instead of dropping to `GeneralWeak` and losing `edit` / `apply_patch` on Turn-1 Step-1.
- **Accurate Team Overlay & DSH `0.4.x` Interactive Tool Names (`catalog.rs`)**: Removed `send_message` from `inferred_team` (since `@deepseek-ai/dsh-tool-subagent-control` registers `send_message` in non-team sessions), added `cua_run_code`, `worktree_enter`, `user_terminal_list`, and `user_terminal_read` to `InteractiveOps`, and aligned progress guidance with `dsh-timeline` `todo_write` masking.

## 0.5.3 (2026-12-29)

### Fixed
- **DSH `0.4.x` Preset Boot Fix (`workflow-ptc` / `tool-workflow never started`)**: Removed the legacy `delegation` `cordis:group` (`isolate.workflowEngine`), `@deepseek-ai/dsh-workflow-ptc`, and `@deepseek-ai/dsh-tool-workflow` entries from `cordis.patch.yml` (both packages were removed from `@deepseek-ai/dsh-base@0.4.0-rc.1`), mounting `tool-subagent-control`, `tool-subagent`, and `tool-subagent-fork` directly under `preset-anchored.config.plugins` to match `@deepseek-ai/dsh-web-app@0.4.0-rc.1`'s `presets/standard.patch.yml` while remaining compatible with DSH `0.3.x`.
- **Exact npm SemVer Prerelease Range & Contract Guard**: Updated `engines.dsh` to `>=0.3.0-rc.2 <0.4 || >=0.4.0-rc.1 <0.5`, normalized `repository.url` to `git+https://...`, and added regression checks in `scripts/package-check.mjs` and `test/shell/plugin.test.ts`.

## 0.5.2 (2026-12-28)

### Fixed
- **DSH `0.4.x` Compatibility (`SECTION_ORDERS` Removal Guard)**: Filtered non-finite/`undefined` results from `ctx.systemPrompt.getSectionOrder(...)` (since `@deepseek-ai/dsh-system-prompt@0.4.0-rc.1` removed `STRUCTURED_OUTPUT`, which previously JSON-serialized as `null` and failed Rust `CoreConfig::from_json` validation) and guarded `DEPLOYMENT_PERSONA_PREFIX` with a `0` fallback. Widened `engines.dsh` to `>=0.3.0-rc.2 <0.5`.

## 0.5.1 (2026-12-25)

### Fixed
- **Bounded Session Tracking (FIFO Cap `512`)**: Added `MAX_TRACKED_SESSIONS = 512` and `session_order: VecDeque<String>` eviction in `crates/anchored-core/src/runtime.rs`, keeping `sessions` and `session_order` strictly consistent across long-running hosts.
- **Full-Power Exit Contract & Context Re-Suppression**: `Runtime::set_full_power(session_id, false)` now restores `suppress_contexts: Some(true)` for promoted/restricted sessions; `src/plugin.ts` tracks externally applied Full-Power states (`command`/`config`) in `externalFullPowerApplied` and cleanly exits back to base `AnchorMode` persona when revoked or removed (`/token-guard turbo auto`).
- **Complete `session/disposed` Cleanup**: Listens to `session/disposed` alongside `agent/disposed` and `agent.ctx.effect` to release Turn-1 tool restrictions, suppressions, and shared map state even when `agent/disposed` is omitted.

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
