# @harnessagent/anchored-preset

Rust + N-API multi-signal task-anchoring and deadlock-free bootstrap plugin for DeepSeek Harness (`>=0.2.3-alpha.4 <0.3`).

## Architecture

- **Rust decision core (`crates/anchored-core`)**: `#![forbid(unsafe_code)]`, owning event normalization, 8-mode first-turn intent classification, monotonic session FSM (`agentOfficeAnchoredBootstrap`), `visible ∩ inherited` bootstrap catalog selection, index-based prompt planning, and the per-session `Runtime` state table.
- **N-API bridge (`crates/anchored-napi`)**: exposes `AnchoredRuntime` (ABI v2) with `std::panic::catch_unwind` FFI protection and tolerant object reading.
- **Thin TypeScript Cordis shell (`src/`)**: exports `name`, `inject`, Schemastery `Config`, and `apply`, forwards host facts (`ctx.tools.getAll`, `ctx.planMode.get`, `ctx.systemPrompt.getSectionOrder`), and executes directives (`agent.ctx.get('tools').restrict`, `agent.ctx.get('systemPrompt').suppressRuntimeContext`).
- **Bundle composition (`cordis.patch.yml`)**: inserts `anchored-tool-bootstrap` into the active DSH profile.

## Configuration

| Key | Type | Default | Description |
| --- | --- | --- | --- |
| `promoteOnTurnEnd` | `boolean` | `true` | Promote to full tool catalog on `turn/end` even if Turn 1 executed zero tool calls. |
| `preserveGuardrailSections` | `boolean` | `true` | Retain `plan:*`, `team:*`, PTC, structured-output, `complete`, `replacement`, and `retire` sections on Turn 1. |
| `clearOptionalContexts` | `boolean` | `true` | Suppress optional runtime contexts via `suppressRuntimeContext()` once anchored (required contexts stay intact). |
| `maxClassifyBytes` | `number` | `32768` | Maximum UTF-8 prefix bytes inspected from the first user message (`256..=1048576`). |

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

## Install into a DSH Profile

```sh
dsh plugin --profile <name> add link:/path/to/plugins/anchored-preset
dsh --profile <name> --dump-config
```
