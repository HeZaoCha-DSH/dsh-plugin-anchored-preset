# dsh-anchored-preset

[![GitHub](https://img.shields.io/badge/GitHub-Global-181717?logo=github)](https://github.com/HeZaoCha-DSH/dsh-plugin-anchored-preset)
[![CNB](https://img.shields.io/badge/CNB-%E5%9B%BD%E5%86%85%E9%AB%98%E9%80%9F%E9%95%9C%E5%83%8F-2B7489)](https://cnb.cool/he.zaocha/Harness-Agent/anchored-preset)
[![npm](https://img.shields.io/npm/v/dsh-anchored-preset?label=npm)](https://www.npmjs.com/package/dsh-anchored-preset)
[![DSH Market](https://img.shields.io/badge/DSH-Plugin%20Market-4F46E5)](https://cnb.cool/he.zaocha/Harness-Agent/dsh-plugin-market)

Rust + N-API multi-signal task-anchoring and deadlock-free bootstrap plugin for DeepSeek Harness (`^0.3.0-rc.2`).

> Inspired by and refactored from the open-source DeepSeek Harness two-phase anchored preset concept (e.g., `dsh-anchored-standard`). Licensed under MIT.

## Architecture

- **Rust decision core (`crates/anchored-core`)**: `#![forbid(unsafe_code)]`, owning event normalization, 8-mode first-turn intent classification (with `LazyLock` single-pass two-byte-indexed scanning) + Full-Power ("满血模式") intent detection, monotonic session FSM (`agentOfficeAnchoredBootstrap`), `visible ∩ inherited` bootstrap catalog selection (supporting `document_*` and `apply_patch`), index-based prompt planning (`PERSONA_FULL_POWER`, `PERSONA_REACT`, `PERSONA_SPEC`, etc.), and the per-session `Runtime` state table.
- **N-API bridge (`crates/anchored-napi`)**: exposes `AnchoredRuntime` (ABI v5, Rust `1.100.1`) with `std::panic::catch_unwind` FFI protection, `MAX_CONTENT_BLOCKS` bounding, `isFullPower` / `setFullPower`, and lightweight `hasText` section planning.
- **Thin TypeScript Cordis shell (`src/`)**: exports `name`, `inject`, Schemastery `Config`, and `apply`, forwards host facts (`ctx.tools.getAll`, `ctx.planMode.get`, `ctx.systemPrompt.getSectionOrder`), and executes directives (`agent.ctx.get('tools').restrict`, `agent.ctx.get('systemPrompt').suppressRuntimeContext`).
- **Bundle composition (`cordis.patch.yml`)**: declares the standalone `anchored` (`锚定模式`) agent preset alongside DSH's built-in presets (leaving `standard` completely untouched) and keeps `anchored-tool-bootstrap` on the host plane scoped to `targetPresets: ["anchored"]` so live editing in the Preset Editor never causes duplicate projection key conflicts.

## Install into a DSH Profile

From **npmjs.org** (global default, no token required):

```sh
dsh plugin --profile <name> add dsh-anchored-preset
dsh --profile <name> --dump-config
```

Or from the public **CNB npm registry** (China mirror, no token required):

```sh
dsh plugin --profile <name> add dsh-anchored-preset --registry=https://npm.cnb.cool/he.zaocha/Harness-Agent/Plugins/plugins/-/packages/
dsh --profile <name> --dump-config
```

Or subscribe to the public DSH market index in **Plugins → Experimental plugins → Custom plugin markets → Discover → Add index source**:

```text
https://cnb.cool/he.zaocha/Harness-Agent/dsh-plugin-market/-/git/raw/main/index.json
```

## Configuration

| Key | Type | Default | Description |
| --- | --- | --- | --- |
| `promoteOnTurnEnd` | `boolean` | `true` | Promote to full tool catalog on `turn/end` even if Turn 1 executed zero tool calls. |
| `preserveGuardrailSections` | `boolean` | `true` | Retain `plan:*`, `team:*`, PTC, structured-output, `complete`, `replacement`, and `retire` sections on Turn 1. |
| `clearOptionalContexts` | `boolean` | `true` | Suppress optional runtime contexts via `suppressRuntimeContext()` once anchored (required contexts stay intact). |
| `fullPowerAutoDetect` | `boolean` | `true` | Automatically activate Full-Power mode ("满血模式", unlimited rigor + full catalog) when prompts request it. |
| `maxClassifyBytes` | `number` | `32768` | Maximum UTF-8 prefix bytes inspected from the first user message (`256..=1048576`). |
| `skipSubagents` | `boolean` | `true` | Skip subagent child sessions (`header.origin === 'subagent'`). |
| `targetPresets` | `string[]` | `["anchored"]` | Preset IDs to anchor when `agentPresets` is active; `[]` anchors all non-PTC presets. |
| `debug` | `boolean` | `false` | Emit zero-secret diagnostic summaries (`mode`, tool counts, fallback reason) via `ctx.logger.debug`. |

## Build & Verify

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
pnpm install --frozen-lockfile
pnpm build
pnpm typecheck
pnpm lint
pnpm exec vitest run --coverage
pnpm package:check -- --require-native
```
