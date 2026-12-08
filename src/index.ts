/**
 * `@harnessagent/anchored-preset` public entrypoint.
 */

export {
  apply,
  applyWithEngine,
  extractMessageText,
  inject,
  name,
  normalizeSessionEvent,
} from './plugin.js'
export type {
  ApplyWithEngineOptions,
  HostAgent,
  HostAssembleContext,
  HostContext,
  HostPromptPresentation,
  HostSession,
  HostSessionEvent,
  HostToolsService,
  HostUserMessage,
} from './plugin.js'

export {
  CONFIG_SCHEMA_VERSION,
  DEFAULT_MAX_CLASSIFY_BYTES,
  MAX_MAX_CLASSIFY_BYTES,
  MIN_MAX_CLASSIFY_BYTES,
  resolveConfig,
  toCoreConfig,
} from './config.js'
export type { CoreConfigJson, PluginConfig, ResolvedConfig } from './config.js'

export {
  ANCHOR_MODES,
  NATIVE_MODULE_PATH,
  NativeUnavailableError,
  createAnchoredEngine,
  loadRawNativeCore,
  nativePlatformArch,
  resolveNativeModulePath,
} from './native.js'
export type {
  AnchorMode,
  AnchoredEngine,
  CatalogDecision,
  CatalogRequest,
  ClassificationReport,
  LoadNativeCoreOptions,
  NativeUnavailableReason,
  PromptAssembleRequest,
  PromptSectionItem,
  RawAnchoredCore,
  SessionAnchorState,
  SessionEventInput,
} from './native.js'
