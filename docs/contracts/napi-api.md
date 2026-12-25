# N-API 契约（`AnchoredRuntime` ABI v5）

- 导出类：`AnchoredRuntime`（位于 `native/<platform>-<arch>/anchored_core.node`）
- `ABI_VERSION = 5`（TS 加载器在构造后立即调用 `abiVersion()` 校验，不匹配则抛出 `NativeUnavailableError('abi-mismatch')`）
- 所有导出方法均包裹在 `std::panic::catch_unwind` 中；错误统一格式为 `AnchoredError:<code>:<json>`。

## 方法列表

| 方法 | 签名 | 说明 |
| --- | --- | --- |
| `constructor(configJson)` | `(string) => AnchoredRuntime` | 解析并校验 `CoreConfig` v2 JSON |
| `abiVersion()` | `() => number` | 返回 `5` |
| `coreVersion()` | `() => string` | 返回 `anchored-core` crate 版本 |
| `foldableEventTypes()` | `() => string[]` | 返回可触发投影状态迁移的事件类型表 |
| `liveEventTypes()` | `() => string[]` | 返回运行时监听的事件类型表 |
| `projectionInit()` | `() => { mode: null, promoted: false, fullPower?: boolean }` | 初始持久化投影状态 |
| `projectionApply(state, event)` | `(ProjectionState, object) => ProjectionState \| null` | 折叠单个事件；状态未变返回 `null` |
| `prepare(sessionId, persisted, claimed, facts)` | `(...) => Directive` | 幂等初始化会话并返回首轮限制/抑制/满血指令 |
| `onSessionEvent(sessionId, event)` | `(...) => { directive, needsFacts }` | 折叠实时事件；遇到 `plan/mode` 时置 `needsFacts = true` |
| `reevaluate(sessionId, facts)` | `(...) => Directive` | 根据最新 `HostFacts` 重算 Turn-1 限制 |
| `reportRestrictFailed(sessionId)` | `(string) => Directive` | 宿主 `restrict()` 抛错时回滚受限与抑制状态 |
| `disposeSession(sessionId)` | `(string) => Directive` | 移除会话并返回待释放的清理指令 |
| `assemblePrompt(sessionId, modelId, planActive, sections)` | `(...) => PromptPlan \| null` | 返回 `{ personaText, keep: number[] }`；`null` 表示原样透传 |
| `isFullPower(sessionId)` | `(string) => boolean` | 查询当前会话是否处于满血模式 |
| `setFullPower(sessionId, enabled)` | `(string, boolean) => Directive` | 切换满血模式并返回权限释放与恢复指令 |
| `dispose()` | `() => void` | 清空运行时会话表 |
