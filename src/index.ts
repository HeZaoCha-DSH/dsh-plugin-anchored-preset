/**
 * `@harnessagent/anchored-preset` public entrypoint.
 */

export { Config, apply, applyWithRuntime, inject, name } from './plugin.js'
export type { ApplyOptions } from './plugin.js'

export { ANCHOR_MODES, NativeUnavailableError } from './native.js'
export type { AnchorMode, NativeUnavailableReason } from './native.js'
