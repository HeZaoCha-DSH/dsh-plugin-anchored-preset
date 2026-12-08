# ADR 0001: Rust 决策内核 + 极薄 TypeScript Cordis 外壳

- 状态：已采纳（`v0.2.0`）

## 背景

`@harnessagent/anchored-preset` 需要接入 DeepSeek Harness（DSH）的 Cordis 插件系统。DSH 要求插件以 JS/TS 模块形式导出 `name`、`inject`、`Config`（Schemastery）与 `apply`，并通过 `ctx.on`、`ctx.effect`、`ctx.tools.restrict`、`ctx.systemPrompt.suppressRuntimeContext` 与宿主交互。

## 决策

采用 **Functional Core (Rust) + Imperative Shell (TypeScript)** 架构：

1. **Rust 内核（`crates/anchored-core`）** 持有全部纯决策逻辑与每会话状态表：
   - 事件归一化与文本提取（`event.rs`）
   - 8 类首轮意图分类器（`classifier.rs`）
   - 单调无死锁状态机（`fsm.rs`）
   - 基于 `visible ∩ inherited` 的 Turn-1 工具白名单解析（`catalog.rs`）
   - 基于索引保留的提示词规划（`persona.rs`）
   - 会话状态表与 `Directive` 指令生成（`runtime.rs`）
2. **N-API 桥接（`crates/anchored-napi`）** 导出有状态的 `AnchoredRuntime` 类，使用强类型 `#[napi(object)]` DTO 传输高频事件、事实与指令，仅 `CoreConfig`（v2）沿用一次性 JSON 字符串。
3. **TypeScript 外壳（`src/`）** 保留最小化的 Cordis 生命周期胶水（约 200 行）：
   - 导出 `name`、`inject`、Schemastery `Config`、`apply`
   - 采集宿主事实（`ctx.tools.getAll`、`ctx.planMode.get`、`history.stateOf`）
   - 执行 Rust 返回的 `Directive`（`restrict` / `suppressRuntimeContext` / disposer 管理）

## 关键不变式

1. **重入安全**：Rust 方法只接收宿主事实并返回 `Directive` 或 `PromptPlan`，**绝不回调宿主**。因此宿主在 `restrict()` 等调用期间同步触发新事件时，不会在 Rust `&mut self` 借用期内重入。
2. **Same-Reference 投影规则**：`projectionApply` 在状态未变时返回 `null`，TS 外壳据此返回原 `state` 引用，满足 DSH `Object.is` 一致性契约。
3. **Fail Loud & 无静默 JS 回退**：原生模块缺失、ABI 不匹配或配置校验失败时直接抛出 `NativeUnavailableError`，让 Cordis Fiber 进入 `FAILED` 状态。
